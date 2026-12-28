//! C text for functions: does it say what the source says, and does nothing get out of hand?
#![cfg(windows)]
mod common;
use common::*;
use hexed::{
    core::{
        buffer::Snapshot,
        jobs::{Job, Token},
    },
    re::{
        call,
        decompile::*,
        graph::Way,
        image::{self, Image},
        know::{self, Knowledge, Project},
        source::Lines,
        sym::{DebugState, Options},
    },
};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    process::Command,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// This very program as the helper, so that hexed itself need not run.
fn helped_by(test: &'static str) -> Decompiler {
    Decompiler::with(move || helper_command(test))
}

fn helper_command(test: &str) -> std::io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--exact", test, "--nocapture"]).env("HEXED_HELPER", "1");
    Ok(command)
}

static DECOMPILER: LazyLock<Decompiler> = LazyLock::new(|| helped_by("helper"));

#[test]
fn helper() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        serve();
    }
}

#[test]
fn helper_that_dies() {
    if std::env::var_os("HEXED_HELPER").is_some() {
        thread::spawn(|| {
            thread::sleep(Duration::from_millis(300));
            std::process::exit(77);
        });
        serve();
    }
}

struct Book {
    snap: Snapshot,
    image: Arc<Image>,
    know: Knowledge,
    notes: BTreeMap<u64, String>,
    went: BTreeMap<u64, u64>,
    exports: HashMap<String, u64>,
}

impl Book {
    /// With what its PDB says, or as if there were none.
    fn new(path: &Path, debug: bool, project: &Project) -> Self {
        let bytes = std::fs::read(path).unwrap();
        let headers = Arc::new(image::parse(&bytes).unwrap());
        let snap = Snapshot::from_vec(bytes);
        let token = Token::default();
        let options = Options { chosen: (!debug).then(|| "no such file".into()), ..Default::default() };
        let facts = know::facts(&snap, Some(&headers), headers.arch, Some(path), &options, None, &token);
        let mut know = know::assemble(snap.len(), Some(&headers), headers.arch, &facts, None, project);
        if let DebugState::Loaded { from, .. } = &know.debug {
            know.locals = Some(Arc::new(Lines::open(from, &snap, &headers, &token).unwrap()));
        }
        let image = know.image.clone().unwrap();
        let exports = exports(path).into_iter().map(|(n, rva)| (n, rva + image.base)).collect();
        Self { snap, image, know, exports, notes: project.notes.clone(), went: BTreeMap::new() }
    }

    fn known(&self) -> Known<'_> {
        Known { image: &self.image, snap: &self.snap, know: &self.know, notes: &self.notes, thumb: true, went: &self.went }
    }

    /// With its blocks.
    fn boxed(&self, at: u64) -> Result<Pseudo, String> {
        DECOMPILER.decompile(&self.known(), at, &Limits { boxes: true, time: Duration::from_secs(60), ..Default::default() }, &Token::default())
    }

    fn pseudo(&self, name: &str) -> Pseudo {
        DECOMPILER.decompile(&self.known(), self.exports[name], &Limits::default(), &Token::default()).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// Its text in one line, with single spaces.
    fn flat(&self, name: &str) -> String {
        flat(&self.pseudo(name).text)
    }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The fixture for x64 and, if there is a compiler for it, for x86.
fn fixtures() -> impl Iterator<Item = (u32, Fixture)> {
    [64, 32].into_iter().filter_map(|bits| Some((bits, build("pseudo", bits)?)))
}

/// Parts that the text has to have, in this order. A name alone is for both builds of a function,
/// `_fast` and `_slow` behind it for one.
const SAYS: &[(&str, &[&str])] = &[
    ("blend", &["(float a,float b,float t)", "(b - a) * t"]),
    ("by_table", &["int ", "by_table", "(*steps[which])(n)"]),
    ("careful", &["if (n < 0) {", "give_up(3); }", "return n * 5;"]),
    ("fill", &["void ", "(Item *item,int32_t id)", "item->id = id;", "item->kind = 5;", "}"]),
    ("fill", &["item->scores[2] = id * 10;"]),
    ("fill", &["item->next = &first;"]),
    ("guarded", &["int ", "(int32_t *from)", "+ 1000;"]),
    ("methods_slow", &["Counter::add(c,3)", "return"]),
    ("open_log", &["= CreateFileW(L\"C:\\\\hexed.log\",GENERIC_READ|GENERIC_WRITE,FILE_SHARE_READ, (SECURITY_ATTRIBUTES *)0x0,OPEN_EXISTING,0,(void *)0x0);", "OutputDebugStringA(\"no log file\");", "return"]),
    ("other", &["sink = n;", "return n ^ 0x55;"]),
    ("pick", &["switch(which) {", "case 0:", "other(0xb)", "case 1:", "other(0x16)", "+ 1", "case 2:", "other(0x21)", "* 3", "case 3:", "other(0x2c)", "9;", "case 4:", "other(0x37)", "/ 7", "case 5:", "other(0x42)", "+ 0x4d2", "default:", "case 9:", "other(0x4d)", "& 0xf0"]),
    ("sum_slow", &["total = 0;", "for (i = 0; i < count; i = i + 1) { if (100 < values[i]) { total = total + values[i]; } } return total;"]),
    ("tail", &["other(n + 3)"]),
    ("weigh", &["double ", "(Item *item)", "0.0;", "+ 2.5", "return"]),
    ("weigh", &["->weight"]),
    ("weigh_slow", &["; item"]),
    ("weigh", &["->next"]),
    (
        "find_export_slow",
        &[
            "(HINSTANCE__ *modHandle,char *name)",
            "ntHeaders = (_IMAGE_NT_HEADERS",
            "dosHeader->e_lfanew);",
            "imgExportDir = (_IMAGE_EXPORT_DIRECTORY *) (",
            ".VirtualAddress);",
            "ordsPtr = (uint16_t *)((",
            "modHandle + ",
            "imgExportDir->AddressOfNameOrdinals);",
            "i = 0;",
            "imgExportDir->NumberOfNames <= i",
            "found[at] == name[at]",
            "funcsPtr[ordsPtr[i]]);",
        ],
    ),
];

#[test]
fn it_says_what_the_source_says() {
    for (bits, f) in fixtures() {
        let book = Book::new(&f.path, true, &Project::default());
        for (name, parts) in SAYS {
            let both = [name.to_string(), format!("{name}_slow")];
            for name in both.iter().filter(|n| book.exports.contains_key(*n)) {
                let text = book.flat(name);
                let mut rest = &*text;
                for part in *parts {
                    let at = rest.find(part).unwrap_or_else(|| panic!("{bits} bits, {name}: no {part:?} in\n{}", book.pseudo(name).text));
                    rest = &rest[at + part.len()..];
                }
            }
        }
        if bits == 64 {
            let text = book.flat("wide");
            assert!(text.contains("return a + b ^ a >> 5;"), "{text}");
            // What the text leaves out is at least named.
            assert!(book.flat("guarded").contains("/* An exception from here up to"));
        }
    }
}

/// For a look at everything: `ONLY=sum cargo test --test pseudo show -- --ignored --nocapture`.
#[test]
#[ignore]
fn show() {
    let only = std::env::var("ONLY").unwrap_or_default();
    for (bits, f) in fixtures() {
        for debug in [true, false] {
            let book = Book::new(&f.path, debug, &Project::default());
            let mut names: Vec<_> = book.exports.keys().filter(|n| n.contains(&only) && !["sink", "first", "steps"].contains(&n.as_str())).collect();
            names.sort();
            for n in names {
                println!("//// {bits} {debug} {n}\n{}", book.pseudo(n).text);
            }
        }
    }
}

/// What the user says in hexed is what the text says, also for a file without debug information.
#[test]
fn the_users_names_and_types_are_in_it() {
    for (bits, f) in fixtures() {
        let known = Book::new(&f.path, true, &Project::default());
        let at = known.exports["find_export_slow"];
        let mut project = Project::default();
        project.protos.insert(at, "void *find_export_slow(HMODULE modHandle, const char *wanted)".into());
        project.names.insert(known.exports["other"], "scramble".into());
        project.notes.insert(known.image.va_to_offset(known.exports["other"]).unwrap(), "Easy to undo.".into());
        for (offset, name, _) in know::Locals::slots(&**known.know.locals.as_ref().unwrap(), at) {
            let ty = match &*name {
                "imgExportDir" => "IMAGE_EXPORT_DIRECTORY *",
                "ordsPtr" => "WORD *",
                _ => "",
            };
            if offset < 0 {
                project.slots.insert((at, offset), (if name == "i" { "round".into() } else { name }, ty.into()));
            }
        }
        let book = Book::new(&f.path, false, &project);
        let text = book.flat("find_export_slow");
        for part in ["modHandle,char *wanted)", "ordsPtr = (WORD *)(", "imgExportDir->AddressOfNameOrdinals", "round = 0;", "ordsPtr[round]"] {
            assert!(text.contains(part), "{bits} bits: no {part:?} in\n{}", book.pseudo("find_export_slow").text);
        }
        assert!(book.flat("tail_slow").contains("scramble("), "{}", book.flat("tail_slow"));
        assert!(book.flat("other").contains("/* Easy to undo. */"), "{}", book.flat("other"));
    }
}

/// Nobody says what the parameter is. That something 3C behind it is added to it says all.
#[test]
fn the_headers_of_windows_are_recognised_without_any_names() {
    for (bits, f) in fixtures() {
        let book = Book::new(&f.path, false, &Project::default());
        let p = book.pseudo("find_export_slow");
        let text = flat(&p.text);
        for part in [
            "module,char *",
            "dosHeader = (IMAGE_DOS_HEADER *)module;",
            "dosHeader->e_lfanew);",
            "exportDirectory = (IMAGE_EXPORT_DIRECTORY *) (module + ",
            "(ntHeaders->OptionalHeader).DataDirectory[0].VirtualAddress);",
            "nameOrdinals = (WORD *)(module + ",
            "exportDirectory->AddressOfNameOrdinals);",
            "exportDirectory->NumberOfNames <=",
            "return module + ",
            "functions[nameOrdinals[",
        ] {
            assert!(text.contains(part), "{bits} bits: no {part:?} in\n{}", p.text);
        }
        assert!(p.variables.iter().all(|v| v.guess));
        let field = p.marks.iter().find(|m| m.means == Means::Field("IMAGE_EXPORT_DIRECTORY".into(), 0x24)).unwrap();
        assert!(p.fields.contains(&(field.at.unwrap(), "IMAGE_EXPORT_DIRECTORY".into(), 0x24)), "{:X?}", p.fields);
        // The compiler left nothing of the headers but numbers, and all in registers.
        let p = book.pseudo("find_export");
        for part in ["exportDirectory->NumberOfNames != 0", "exportDirectory->AddressOfNameOrdinals + module"] {
            assert!(flat(&p.text).contains(part), "{bits} bits: no {part:?} in\n{}", p.text);
        }
        // What the user says comes first, wherever a variable is kept.
        let at = book.exports["find_export"];
        let storage = |p: &Pseudo, n: &str| p.variables.iter().find(|v| v.name == n).unwrap_or_else(|| panic!("no {n} in\n{}", p.text)).storage.clone().unwrap();
        let mut project = Project::default();
        project.vars.insert(at, vec![(storage(&p, "exportDirectory"), "exports".into(), "IMAGE_EXPORT_DIRECTORY *".into()), (storage(&p, "text"), "candidate".into(), String::new())]);
        project.protos.insert(at, "void *find_export(BYTE *image, const char *wanted)".into());
        let p = Book::new(&f.path, false, &project).pseudo("find_export");
        for part in ["(BYTE *image,char *wanted)", "exports->NumberOfNames != 0", "candidate["] {
            assert!(flat(&p.text).contains(part), "{bits} bits: no {part:?} in\n{}", p.text);
        }
        assert!(p.variables.iter().filter(|v| ["image", "wanted", "exports", "candidate"].contains(&&*v.name)).all(|v| !v.guess), "{:?}", p.variables);
    }
}

/// What is made of a text for the listing and for the values at a stop.
#[test]
fn a_text_says_where_things_are() {
    for (bits, f) in fixtures() {
        let book = Book::new(&f.path, false, &Project::default());
        let known = book.known();
        let mut guesses = Guesses::default();
        for (name, &at) in &book.exports {
            if !book.image.section_of(at).is_some_and(|s| s.exec) {
                continue;
            }
            let p = book.pseudo(name);
            let flow = Flow::new(&p, at, known.end(at), &known);
            let lines = Statements::new(&p, at, known.end(at), &known);
            for n in 1..=p.text.lines().count() as u32 {
                if let Some(va) = lines.entry(n) {
                    assert!(lines.whole(n).contains(&lines.line(va).unwrap()), "{bits} {name}: line {n} begins at {va:X}, which is elsewhere in\n{}", p.text);
                }
            }
            // Nobody has touched anything yet.
            for (n, v) in p.variables.iter().enumerate() {
                if let Some(Storage::Register(_, 0)) = v.storage && !v.name.starts_with("in_") {
                    let kept = flow.kept(&p, n as u32, at);
                    assert!(matches!(kept, Ok(Kept::Register(_))) || kept.is_err_and(|e| e.contains("table")) || v.name.starts_with("param") && kept.is_err(), "{bits} {name}: {v:?} {kept:?}");
                }
            }
            assert!(guesses.learn(at, Some((&p, &flow))) && !guesses.learn(at, Some((&p, &flow))));
            // The user can go on from what is written there.
            let head = guesses.proto(at).unwrap();
            if let Err(e) = call::parse(head, &book.know.types, bits) {
                panic!("{head}: {e}");
            }
        }
        let at = book.exports["find_export_slow"];
        assert!((-0x80..0).any(|n| guesses.slot(at, n) == Some(("nameOrdinals", "WORD *"))), "{bits}: {guesses:?}");
        if bits == 64 {
            assert_eq!(guesses.slot(at, 8), Some(("module", "ulonglong")), "put away where the caller has left room");
        }
        assert!(guesses.learn(at, None) && guesses.slot(at, 8).is_none());
    }
}

/// A variable that is set in one register and lives in another is in that one once it was moved there, and before that
/// nobody takes what is still in it for the variable. The text knows it by a third or one of these.
#[test]
fn a_variable_is_where_it_was_moved_to() {
    let Some(f) = build("pseudo_ui", 64) else { return };
    let book = Book::new(&f.path, false, &Project::default());
    let (at, known) = (book.exports["kept_over"], book.known());
    let p = book.pseudo("kept_over");
    let mut code = vec![0; (known.end(at) - at) as usize];
    let len = known.bytes(at, &mut code);
    let insns: Vec<_> = iced_x86::Decoder::with_ip(64, &code[..len], at, 0).into_iter().take_while(|i| !i.is_invalid()).collect();
    let after = insns.iter().position(|i| i.is_call_near()).unwrap() + 1;
    let (moved, compared) = (&insns[after], insns.iter().rfind(|i| i.mnemonic() == iced_x86::Mnemonic::Cmp && i.op_kind(1) != iced_x86::OpKind::Register).unwrap());
    assert!(moved.mnemonic() == iced_x86::Mnemonic::Mov && moved.op1_register() == iced_x86::Register::EAX && moved.op0_register() == compared.op0_register(), "{moved} {compared}");
    let place = p.text.find(" != 3").unwrap_or_else(|| panic!("{}", p.text));
    let Some(Means::Variable(var)) = p.marks.iter().find(|m| m.range.end as usize == place).map(|m| m.means.clone()) else { panic!("{}", p.text) };
    let flow = Flow::new(&p, at, known.end(at), &known);
    let is = |va: u64| flow.kept(&p, var, va);
    // On return it is copied once more, and is in both.
    let (lasts, result) = (Ok(Kept::Register(moved.op0_register())), Ok(Kept::Register(moved.op1_register())));
    let copied = insns.iter().any(|i| i.ip() > moved.ip() && i.ip() < compared.ip() && i.mnemonic() == iced_x86::Mnemonic::Mov && i.op1_register() == moved.op0_register() && i.op0_register() == iced_x86::Register::EAX);
    assert!(is(compared.ip()) == lasts || copied && is(compared.ip()) == result, "{:?}\n{}", is(compared.ip()), p.text);
    // As long as the calls in the loop run, only one of them lasts.
    let again = insns.iter().filter(|i| i.is_call_near()).nth(1).unwrap();
    assert_eq!([again.ip(), again.next_ip()].map(is), [lasts; 2], "{}", p.text);
    // What a call has just returned is not yet where the old value still is.
    assert_eq!([insns[after - 1].ip(), moved.ip()].map(is), [lasts, result], "{}", p.text);
}

#[test]
fn every_token_has_its_meaning() {
    for (bits, f) in fixtures() {
        let book = Book::new(&f.path, true, &Project::default());
        let end = |start: u64| book.know.starts.iter().copied().find(|&s| s > start).unwrap();
        for name in ["find_export_slow", "pick", "by_table", "open_log", "fill"] {
            let p = book.pseudo(name);
            let start = book.exports[name];
            let mut done = 0;
            for m in &p.marks {
                let r = m.range.start as usize..m.range.end as usize;
                assert!(r.start >= done && r.start < r.end, "{name}: {m:?}");
                assert_eq!(p.text[done..r.start].trim(), "", "{name}: something is left out");
                assert_eq!(p.mark(r.start), Some(m));
                assert!(m.at.is_none_or(|at| (start..end(start)).contains(&at)), "{name}: {m:?}");
                if let Means::Variable(v) = m.means {
                    assert_eq!(p.variables[v as usize].name, p.text[r.clone()]);
                }
                done = r.end;
            }
            assert_eq!(p.text[done..].trim(), "");
            // Each address leads to a line, and most of the function has one.
            let lines = p.lines();
            assert!(lines.len() > 1 && lines.values().flatten().all(|&l| (l as usize) < p.text.lines().count()), "{lines:X?}");
        }
        let p = book.pseudo("find_export_slow");
        let word = |p: &Pseudo, w: &str| p.marks.iter().find(|m| &p.text[m.range.start as usize..m.range.end as usize] == w).cloned().unwrap_or_else(|| panic!("no {w} in\n{}", p.text));
        let field = word(&p, "AddressOfNameOrdinals");
        assert_eq!((field.kind, &field.means), (Kind::Field, &Means::Field("_IMAGE_EXPORT_DIRECTORY".into(), 0x24)));
        // `mov eax, [rax+24h]` is the instruction that reads it.
        let mut code = [0; 3];
        book.known().bytes(field.at.unwrap(), &mut code);
        assert_eq!(code[2], 0x24, "{bits} bits: {code:X?}");
        let slot = know::Locals::slots(&**book.know.locals.as_ref().unwrap(), book.exports["find_export_slow"]).into_iter().find(|s| s.1 == "ordsPtr").unwrap();
        let Means::Variable(v) = word(&p, "ordsPtr").means else { panic!() };
        assert_eq!(p.variables[v as usize], Variable { name: "ordsPtr".into(), ty: "uint16_t *".into(), storage: Some(Storage::Stack(slot.0)), guess: false });
        let parameter = word(&p, "modHandle");
        let Means::Variable(v) = parameter.means else { panic!() };
        let storage = if bits == 64 { Storage::Register("RCX".into(), 0) } else { Storage::Stack(4) };
        assert_eq!((parameter.kind, &p.variables[v as usize].storage), (Kind::Parameter, &Some(storage)));
        let p = book.pseudo("pick");
        assert_eq!(word(&p, "other").means, Means::Function(book.exports["other"]));
        assert_eq!((word(&p, "0x16").kind, word(&p, "0x16").means), (Kind::Constant, Means::Constant(0x16)));
        assert_eq!(word(&p, "switch").kind, Kind::Keyword);
        assert_eq!(word(&book.pseudo("by_table"), "steps").means, Means::Global(book.exports["steps"]));
        let p = book.pseudo("open_log");
        let Means::Global(text) = word(&p, "\"no log file\"").means else { panic!("{:?}", word(&p, "\"no log file\"")) };
        let mut bytes = [0; 11];
        book.known().bytes(text, &mut bytes);
        assert_eq!(&bytes, b"no log file");
        // A function of Windows leads to the pointer that the file calls it through.
        let Means::Function(import) = word(&p, "CreateFileW").means else { panic!() };
        assert!(book.image.name_at(import).is_some_and(|n| n.contains("CreateFileW")), "{import:X}");
    }
}

#[test]
fn several_at_once_say_the_same_as_one() {
    let (_, f) = fixtures().next().expect("the x64 compiler");
    let book = Book::new(&f.path, true, &Project::default());
    let names = ["find_export", "pick", "sum", "weigh_slow", "open_log"];
    let alone = names.map(|n| book.pseudo(n));
    thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                for (n, alone) in names.iter().zip(&alone) {
                    assert_eq!(&book.pseudo(n), alone);
                }
            });
        }
    });
    DECOMPILER.rest();
    assert_eq!(book.pseudo("sum"), alone[2], "it starts again by itself");
}

/// Nothing but bytes, and a tongue that lies if `lies`.
struct Raw {
    cpu: Cpu,
    code: Vec<u8>,
    lies: bool,
}

const BASE: u64 = 0x40_0000;

impl Context for Raw {
    fn layout(&self) -> Layout {
        let mut sections = vec![(BASE..BASE + self.code.len() as u64, false)];
        if self.lies {
            sections.extend([(0..u64::MAX, true), (7..7, false), (u64::MAX - 1..u64::MAX, false)]);
        }
        Layout { cpu: Some(self.cpu), windows: true, sections }
    }
    fn bytes(&self, va: u64, out: &mut [u8]) -> usize {
        let Some(rest) = va.checked_sub(BASE).and_then(|at| self.code.get(at as usize..)) else { return 0 };
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        n
    }
    fn thing(&self, va: u64) -> Option<Thing> {
        let ty = |n| Ty::Named(["self", "loop", "both", "", "a\"<>&\n*/", "huge", "enum", "missing"][n as usize % 8].into());
        let proto = Proto { ret: ty(va), params: (0..va % 40).map(|i| (["", "x", "int"][i as usize % 3].into(), Ty::Array(Box::new(ty(i)), i as u32 * 0x600_0000))).collect(), more: va.is_multiple_of(3), call: Some(Call::Thiscall) };
        self.lies.then(|| Thing {
            va: va - va % 3,
            name: ["", "<a b=\"'>", "int", "same", "_chkstk"][va as usize % 5].into(),
            is: match va % 4 {
                0 => Is::Function(Function { proto: Some(proto), ends: va.is_multiple_of(8), habit: None }),
                1 => Is::Import(Function { proto: Some(proto), ends: false, habit: None }),
                2 => Is::Data(Some(ty(va / 4))),
                _ => Is::Data(None),
            },
            volatile: va % 7 == 0,
        })
    }
    fn shape(&self, name: &str) -> Option<Shape> {
        let member = |name: &str, ty, offset, bits| Member { name: name.into(), ty, offset, bits };
        Some(match name {
            "self" => Shape::Struct { size: 8, fields: vec![member("me", Ty::Named("self".into()), 0, None), member("", Ty::Named("self".into()).to(), u32::MAX, None)] },
            "loop" => Shape::Alias(Ty::Named("loop".into())),
            "both" => Shape::Union { size: u32::MAX, fields: vec![member("a", Ty::Int(4), 0, Some((250, 250))), member("a", Ty::Float(3), 2, None), member("b", Ty::Named("huge".into()), 0, None)] },
            "huge" => Shape::Struct { size: u32::MAX, fields: (0..3000).map(|i| member("f", Ty::Int(8), i * 3, Some((i as u8, 1)))).collect() },
            "enum" => Shape::Enum { size: 0, values: vec![("".into(), 1), ("x".into(), 1), ("x".into(), u64::MAX)] },
            _ => return None,
        })
    }
    fn frame(&self, function: u64) -> Frame {
        if !self.lies {
            return Frame::default();
        }
        let lie = Proto { ret: Ty::Named("both".into()), params: vec![("".into(), Ty::Named("huge".into())); 9], ..Default::default() };
        let local = |storage, n| Local { storage, name: "v".into(), ty: Some(Ty::Named(n)) };
        let vars = vec![local(Storage::Stack(i32::MIN), "huge".into()), local(Storage::Stack(-8), "self".into()), local(Storage::Stack(-6), "enum".into()), local(Storage::Register("NONE".into(), 1), "both".into()), local(Storage::Register("RAX".into(), BASE), "loop".into()), local(Storage::Passing(u64::MAX, u64::MAX), "huge".into()), local(Storage::Memory(BASE), "x".into())];
        Frame { vars, notes: vec![(function, "*/ </c>\n\0".into()), (u64::MAX, "".into())], guess: Some(lie.clone()), calls: vec![(BASE, lie.clone()), (u64::MAX, lie)], bases: (0..64).map(|i| (BASE + i, i as i64 % 8, "self".into())).collect(), ..Default::default() }
    }
    fn lead(&self, of: &str, at: i64, any: bool) -> Option<Lead> {
        self.lies.then(|| Lead { to: format!("{of}{any}"), ty: Ty::Named(["self", "loop", "both", ""][at as usize % 4].into()), plain: any, name: ["", "int", "v"][at as usize % 3].into(), module: at % 2 == 0, size: [4, 8, 0][at as usize % 3] })
    }
}

/// The same numbers each time.
fn random(seed: u64) -> impl Iterator<Item = u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    std::iter::repeat_with(move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 24) as u8
    })
}

/// Runs work for each number on four threads and hands out how it went.
fn on_all<T: Send>(n: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, T)> = thread::scope(|s| {
        let run = || std::iter::repeat_with(|| next.fetch_add(1, Relaxed)).take_while(|&i| i < n).map(|i| (i, work(i))).collect::<Vec<_>>();
        let threads: Vec<_> = (0..4).map(|_| s.spawn(run)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|o| o.1).collect()
}

/// Random bytes as code, also with nonsense for names, types and variables. `ROUNDS` does more.
#[test]
fn nonsense_does_no_harm() {
    let rounds = std::env::var("ROUNDS").map_or(240, |r| r.parse().unwrap());
    let limits = Limits { time: Duration::from_secs(10), ..Default::default() };
    let done = on_all(rounds, |i| {
        let cpu = [Cpu::X64, Cpu::X86, Cpu::Arm64, Cpu::Thumb, Cpu::Arm][i % 5];
        let mut code: Vec<u8> = random(i as u64 + 1).take(3000).collect();
        // Mostly it is over after a few bytes, so that every other one gets a common beginning.
        if i % 2 == 0 && matches!(cpu, Cpu::X64 | Cpu::X86) {
            code = code.chunks(4).flat_map(|c| [&[[0x8B, 0x03, 0x89, 0x33, 0x0F, 0x74, 0x75, 0xFF][c[0] as usize % 8]], c].concat()).collect();
        }
        let done = DECOMPILER.decompile(&Raw { cpu, code, lies: i % 3 == 0 }, BASE, &limits, &Token::default());
        done.map(|p| p.text.len()).map_err(|e| format!("{i} {cpu:?}: {e}"))
    });
    let failed: Vec<_> = done.iter().filter_map(|d| d.as_ref().err()).collect();
    println!("{} of {rounds} gave text", rounds - failed.len());
    for e in &failed {
        println!("{e}");
        assert!(e.ends_with('.') && !e.contains('\n') && !e.contains("did not start"), "{e}");
    }
    assert!(failed.len() < rounds / 2);
}

/// Adds and jumps over what comes next, so that everything depends on everything.
fn endless(n: usize) -> Raw {
    let code = random(5).take(n).flat_map(|b| [0x03, 0x44, 0x8D, b & 0x7C, 0x31, 0xC8, 0x74, 0x02, 0x01, 0xC1]).chain([0xC3]).collect();
    Raw { cpu: Cpu::X86, code, lies: false }
}

#[test]
fn a_function_that_takes_too_much_is_given_up() {
    let own = helped_by("helper");
    let token = Token::default();
    let run = |raw: &Raw, limits: Limits, token: &Token| own.decompile(raw, BASE, &limits, token).map(|p| p.text.len());
    let (small, long) = (endless(20), endless(3000));
    run(&small, Limits::default(), &token).unwrap();

    let start = Instant::now();
    let e = run(&long, Limits { time: Duration::from_millis(500), ..Default::default() }, &token).unwrap_err();
    assert_eq!(e, "The function takes the decompiler longer than 0.5 seconds.");
    assert!(start.elapsed() < Duration::from_secs(5));

    let e = run(&long, Limits { instructions: 1000, ..Default::default() }, &token).unwrap_err();
    assert_eq!(e, "The function is longer than 1000 instructions.");

    let e = run(&long, Limits { memory: 60 << 20, time: Duration::from_secs(60), ..Default::default() }, &token).unwrap_err();
    assert_eq!(e, "The function takes the decompiler more than 60 MB of memory.");

    // As the user interface does it: whoever drops a job cancels it.
    let (say, heard) = mpsc::channel();
    let job = Job::spawn(|| {}, move |token| {
        let done = helped_by("helper").decompile(&endless(3000), BASE, &Limits::default(), token);
        say.send(done.map(|p| p.text)).unwrap();
    });
    thread::sleep(Duration::from_millis(1500));
    drop(job);
    assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), Err("Cancelled.".into()));

    let e = run(&Raw { cpu: Cpu::X64, code: vec![], lies: false }, Limits::default(), &token).unwrap_err();
    assert_eq!(e, "No C for this function: there are no bytes at 400000.");
    run(&small, Limits::default(), &token).unwrap();
}

#[test]
fn a_helper_that_fails_is_an_error_in_words() {
    let long = endless(3000);
    let run = |d: &Decompiler| d.decompile(&long, BASE, &Limits::default(), &Token::default()).unwrap_err();
    assert_eq!(run(&helped_by("helper_that_dies")), "The decompiler ended in the middle of its work (4D).");
    // Something else that ends at once, and something that is not there.
    assert_eq!(run(&helped_by("no such test")), "The decompiler did not start.");
    assert!(run(&Decompiler::with(|| Ok(Command::new("no such file")))).starts_with("The decompiler could not be started: "));
}

/// One helper does a thousand functions in little more memory than it takes for one.
#[test]
fn nothing_piles_up() {
    let (_, f) = fixtures().next().expect("the x64 compiler");
    let book = Book::new(&f.path, true, &Project::default());
    let started = Arc::new(AtomicUsize::new(0));
    let count = started.clone();
    let own = Decompiler::with(move || {
        count.fetch_add(1, Relaxed);
        helper_command("helper")
    });
    let limits = Limits { memory: 100 << 20, ..Default::default() };
    let names = ["find_export_slow", "pick", "open_log", "weigh", "fill"];
    for i in 0..1000 {
        let name = names[i % names.len()];
        own.decompile(&book.known(), book.exports[name], &limits, &Token::default()).unwrap_or_else(|e| panic!("{i} {name}: {e}"));
    }
    assert_eq!(started.load(Relaxed), 1);
}

#[test]
fn arm_too() {
    let run = |cpu, words: &[u32]| {
        let code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        flat(&DECOMPILER.decompile(&Raw { cpu, code, lies: false }, BASE, &Limits::default(), &Token::default()).unwrap().text)
    };
    // add w0, w0, w1; lsl w0, w0, #2; ret
    let text = run(Cpu::Arm64, &[0x0B01_0000, 0x531E_7400, 0xD65F_03C0]);
    assert!(text.contains("return (param_1 + param_2) * 4;") || text.contains("return (param_1 + param_2) << 2;"), "{text}");
    // add r0, r0, r1; bx lr
    let text = run(Cpu::Arm, &[0xE080_0001, 0xE12F_FF1E]);
    assert!(text.contains("return param_1 + param_2;"), "{text}");
    // The same in the short form.
    let text = run(Cpu::Thumb, &[0x4770_1840]);
    assert!(text.contains("return param_1 + param_2;"), "{text}");
}

/// Functions out of libraries of Windows, which are only read. `EACH` takes more than the few of
/// everyday from every library, and `LIBRARIES` others.
#[test]
fn whole_libraries() {
    let each = std::env::var("EACH").map_or(40, |n| n.parse().unwrap());
    let names = std::env::var("LIBRARIES").unwrap_or("kernel32 msvcrt C:/Windows/SysWOW64/user32.dll".into());
    let limits = Limits { time: Duration::from_secs(60), ..Default::default() };
    for name in names.split(' ') {
        let path = Path::new(r"C:\Windows\System32").join(name).with_extension("dll");
        let book = Book::new(&path, false, &Project::default());
        let starts = &book.know.starts;
        let step = (starts.len() / each).max(1);
        let some: Vec<u64> = starts.iter().copied().step_by(step).collect();
        let done = on_all(some.len(), |i| {
            let start = Instant::now();
            let done = DECOMPILER.decompile(&book.known(), some[i], &limits, &Token::default());
            (start.elapsed(), done.map(|p| p.text.len()).map_err(|e| format!("{:X}: {e}", some[i])))
        });
        let failed: Vec<_> = done.iter().filter_map(|d| d.1.as_ref().err()).collect();
        let mut times: Vec<_> = done.iter().map(|d| d.0).collect();
        times.sort();
        let at = |part: usize| times[(times.len() - 1) * part / 1000];
        println!("{name}: {} functions, median {:?}, 99 % {:?}, longest {:?}, failed {}", done.len(), at(500), at(990), at(1000), failed.len());
        failed.iter().for_each(|e| println!("  {e}"));
        assert!(failed.iter().all(|e| !e.contains("ended in the middle") && !e.contains("failed")), "{failed:?}");
        assert!(failed.len() * 50 <= done.len(), "{failed:?}");
    }
}

/// What the text says of `fixtures/pseudo_more.cpp`, in one line for all builds with a PDB (0) or for
/// one of them: 64, 32, and without a PDB 640, 320.
const MORE: &[(u32, &str, &[&str])] = &[
    // Bits that a shift or a mask leaves out are no reason to take the rest for nothing.
    (0, "nibble", &["return (int)(uint)b >> 4;"]),
    (64, "half", &["return (int)(uint)b >> 1;"]),
    (32, "half", &["return b / 2;"]),
    (64, "low", &["return b & 0xf;"]),
    (32, "low", &["return b & 0x8000000f;"]),
    (0, "wide_nibble", &["return (int)(uint)b >> 4;"]),
    (64, "not_mod", &["return ~(a & 3);"]),
    (32, "not_mod", &["return ~(a & 0x80000003);"]),
    // In C an `int` would be compared.
    (0, "below", &["(1U < 1 - mixed.b[1])"]),
    // Each write and each read of what others may change.
    (0, "counted", &["total = n; total = n + 1; return n * 2 + 1;"]),
    (0, "twice", &["iVar1 = sink; iVar2 = sink; return iVar2 - iVar1;"]),
    (0, "six", &["int32_t e,int32_t f)", "{ sink = f; return (((a - b) + c) - d) + e * f;"]),
    // Two of the same name.
    (0, "two_loops", &["int32_t i_1;", "sum = sum + who[i", "].hp;", "sum = sum + who[i", "].hp * 2;"]),
    // What is put into the room for an argument is not that argument.
    (64, "roomy", &["(int32_t first,int32_t second,int32_t third)", "int32_t answer;", "ask(&answer,second + first); return answer - third;"]),
    // How each function of 32-bit code is called.
    (64, "use_fast", &["fast(n,7,9);", "hidden(n,6);"]),
    (32, "use_fast", &["int __cdecl use_fast(int32_t n)", "fast(n,7,9);", "hidden(n,6);", "return iVar1 - iVar2;"]),
    // Exported as `@fast@12`, whose part before the second @ is empty.
    (32, "", &["int __fastcall fast(int32_t a,int32_t b,int32_t c)", "sink = a; return c * 3 + b * -2 + a;"]),
    (0, "use_slow", &["slow(4,n,5);", "slow(n,7,9);"]),
    (32, "slow", &["int __stdcall slow(int32_t a,int32_t b,int32_t c)", "return a * b - c;"]),
    (0, "use_method", &["Counter::add(c,n,3);"]),
    (32, "use_virtual", &["/* What calls through pointers take is a guess here, as 32-bit code does not say it. */", "(**c->__vfptr)(n);"]),
    (0, "use_body", &["Body::where(b,", ",2.0);", "->y;"]),
    (320, "use_fast", &["int __cdecl use_fast(undefined4 param_1)", "fast(param_1,7,9);", "(param_1,6);"]),
    (320, "use_slow", &["int __cdecl use_slow(", "slow(4,param_1,5);", "slow(param_1,7,9);"]),
    (320, "slow", &["int __stdcall slow("]),
    (320, "use_method", &["(param_1,param_2,3);"]),
    // Helpers of the compiler.
    (0, "mul64", &["{ return a * b; }"]),
    (0, "div64", &["(int64_t a,int64_t b) { return a / b; }"]),
    (0, "rem64", &["(int64_t a,int64_t b) { return a % b; }"]),
    (0, "udiv64", &["(uint64_t a,uint64_t b) { return a / b; }"]),
    (0, "urem64", &["(uint64_t a,uint64_t b) { return a % b; }"]),
    (0, "both64", &["{ return a / b ^ a % b; }"]),
    (0, "shl64", &["return a << (", "by"]),
    (0, "shr64", &["(int64_t a,int32_t by) { return a >> (", "by"]),
    (0, "ushr64", &["(uint64_t a,int32_t by) { return a >> (", "by"]),
    (0, "whole", &["{ return (longlong)(a + a); }"]),
    (0, "fraction", &["{ return (double)a * 0.5; }"]),
    (0, "root", &["return SQRT(a) + 1.0;"]),
    (64, "wave", &["= sin(a);"]),
    (32, "wave", &["= _libm_sse2_sin_precise(a);", " + "]),
    (320, "div64", &["longlong __cdecl div64(", " / CONCAT44(param_4,param_3);"]),
    (320, "wave", &["= _libm_sse2_sin_precise(param_1);"]),
    // What the text leaves out is at least named.
    (0, "caught", &["/* An exception from here up to ", " can be caught at ", "if (3 < n) {", "return n;"]),
    (640, "caught", &["/* An exception from here up to ", " can be caught at "]),
    (320, "caught", &["/* An exception from here up to ", " can be caught at "]),
];

fn more() -> impl Iterator<Item = (u32, Fixture)> {
    [64, 32].into_iter().filter_map(|bits| Some((bits, build("pseudo_more", bits)?)))
}

#[test]
fn what_it_once_said_wrong() {
    let mut wrong = vec![];
    for (bits, f) in more() {
        for debug in [true, false] {
            let book = Book::new(&f.path, debug, &Project::default());
            let kinds = if debug { [0, bits] } else { [bits * 10; 2] };
            for (_, name, parts) in MORE.iter().filter(|m| kinds.contains(&m.0)) {
                let text = book.flat(name);
                assert!(!text.contains("replaced with injection"), "{text}");
                let found = parts.iter().try_fold(&*text, |rest, part| rest.find(part).map(|at| &rest[at + part.len()..]).ok_or(part));
                if let Err(part) = found {
                    wrong.push(format!("{bits} bits, PDB {debug}, {name}: no {part:?} in\n{}", book.pseudo(name).text));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Only where something is not known.
#[test]
fn it_says_so_only_where_it_guesses() {
    for (bits, f) in more() {
        for debug in [true, false] {
            let book = Book::new(&f.path, debug, &Project::default());
            let guesses = |name| book.flat(name).contains("What calls through pointers take");
            assert_eq!(guesses("use_virtual"), bits == 32, "{bits} {debug}");
            for name in ["use_fast", "use_slow", "use_method", "three", "div64", "wave"] {
                assert!(!guesses(name), "{bits} {debug}\n{}", book.pseudo(name).text);
            }
            // The addresses in a remark lead there.
            let p = book.pseudo("caught");
            let to: Vec<_> = p.marks.iter().filter(|m| m.kind == Kind::Comment && m.means != Means::Nothing).map(|m| (&m.means, p.text[m.range.start as usize..m.range.end as usize].trim_end_matches('.'))).collect();
            assert_eq!(to.len(), 2, "{}", p.text);
            assert!(to.iter().all(|(means, word)| **means == Means::Constant(u64::from_str_radix(word, 16).unwrap())), "{to:?}");
        }
    }
}

/// What the user says of a place on the stack counts for what is there, and leaves the rest as the debug
/// information has it.
#[test]
fn names_on_the_stack_are_those_of_their_places() {
    for (bits, f) in more() {
        let plain = Book::new(&f.path, true, &Project::default());
        let word = bits as i32 / 8;
        let named = |function: &str, slots: &[(i32, &str)]| {
            let at = plain.exports[function];
            let mut project = Project::default();
            project.slots.extend(slots.iter().map(|&(slot, name)| ((at, slot), (name.to_string(), String::new()))));
            Book::new(&f.path, true, &project).flat(function)
        };
        // The fifth and the sixth.
        let text = named("six", &[(5 * word, "fifth"), (6 * word, "sixth")]);
        assert!(text.contains("int32_t fifth,int32_t sixth)") && text.contains("+ fifth * sixth;"), "{bits}: {text}");
        // The first ones of x64 are put away in the room for them, which has the name too.
        let text = named("six", &[(word, "first")]);
        assert!(if bits == 32 { text.contains("(int32_t first,int32_t b") } else { text.contains("(int32_t a,int32_t b") }, "{bits}: {text}");
        // A variable keeps its type.
        let slot = know::Locals::slots(&**plain.know.locals.as_ref().unwrap(), plain.exports["three"]).into_iter().find(|s| s.1 == "last").unwrap().0;
        let text = named("three", &[(slot, "newest")]);
        assert!(text.contains("int32_t newest;") && text.contains("sink = newest;") && !text.contains("last"), "{bits}: {text}");
    }
}

/// A PDB says `void ()` of assembler code, which is not to be believed.
#[test]
fn nobody_says_what_assembler_code_takes() {
    let Some((_, f)) = more().find(|f| f.0 == 32) else { return };
    let book = Book::new(&f.path, true, &Project::default());
    let of = |name: &str| book.image.symbols.iter().find(|s| s.name.trim_start_matches('_') == name).unwrap_or_else(|| panic!("no {name}"));
    let s = of("alldiv");
    assert_eq!((&*s.detail, know::described(s, &book.know.types, 32).is_none()), ("? (...)", true));
    assert!(book.know.starts.binary_search(&s.va).is_ok());
    assert_eq!(of("three").detail, "int (int)");
    assert_eq!(of("sink").detail, "volatile int");
}

// ---------------------------------------------------------------- Blocks

/// Runs what stands in the boxes, as far as `fixtures/pseudo_boxes.cpp` needs it: numbers of 32 bits, which
/// know whether they have a sign.
struct Walk<'a> {
    b: &'a Boxes,
    vars: HashMap<String, (i64, bool)>,
    /// What was written to `sink`.
    out: Vec<i64>,
}

impl Walk<'_> {
    fn new(b: &Boxes, n: i64) -> Walk<'_> {
        let head = b.text.split("\n\n").next().unwrap();
        let name = head[head.rfind('(').unwrap()..].trim_matches(['(', ')', ' ', '\n']).rsplit([' ', '*']).next().unwrap().to_string();
        Walk { b, vars: HashMap::from([(name, (n, false))]), out: vec![] }
    }

    fn lines(&self, b: usize) -> Vec<&str> {
        let lines: Vec<&str> = self.b.text.lines().collect();
        lines[self.b.blocks[b].lines.start as usize - 1..self.b.blocks[b].lines.end as usize - 1].to_vec()
    }

    /// From the first box on, through at most so many. Returns whether it came to an end.
    fn run(&mut self, most: usize) -> bool {
        let mut at = 0;
        for _ in 0..most {
            let text = self.lines(at).join(" ");
            let mut way = None;
            // The head has no bracket behind it.
            let text = if at == 0 { text.split_once("  ").map_or(String::new(), |t| t.1.into()) } else { text };
            for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
                let part = part.rsplit("*/").next().unwrap().trim();
                let part = if part.starts_with("case ") || part.starts_with("default:") { part[part.rfind(':').unwrap() + 1..].trim() } else { part };
                if let Some(c) = part.strip_prefix("if ") {
                    way = Some(if self.value(c) != 0 { Way::Taken } else { Way::Falls });
                } else if let Some(c) = part.strip_prefix("switch") {
                    way = Some(Way::Case);
                    let v = self.value(c);
                    let to = |head: &str| self.b.blocks[at].out.iter().map(|o| o.0).filter(|o| self.lines(*o).join(" ").contains(head)).collect::<Vec<_>>();
                    let to = Some(to(&format!("case {v}:"))).filter(|t| !t.is_empty()).unwrap_or_else(|| to("default:"));
                    assert_eq!(to.len(), 1, "{v} in\n{}", self.b.text);
                    at = to[0];
                } else if let Some((to, v)) = part.split_once(" = ") {
                    let v = self.value(v);
                    if to == "sink" {
                        self.out.push(v);
                    }
                    self.vars.insert(to.into(), (v, false));
                } else if part == "return" {
                    return true;
                } else {
                    assert!(part.is_empty() || part.starts_with("ExitProcess"), "{part:?} in\n{}", self.b.text);
                }
            }
            let out = &self.b.blocks[at].out;
            at = match way {
                Some(Way::Case) => at,
                Some(way) => out.iter().find(|o| o.1 == way || o.1 == Way::Always).unwrap_or_else(|| panic!("no {way:?} from box {at} of\n{}", self.b.text)).0,
                None if out.is_empty() => return true,
                None => {
                    assert!(out.len() == 1 && out[0].1 == Way::Always, "box {at} of\n{}\n{:?}", self.b.text, self.b.blocks);
                    out[0].0
                }
            };
        }
        false
    }

    fn value(&self, text: &str) -> i64 {
        let mut words = vec![];
        let mut rest = text.trim();
        while let Some(c) = rest.chars().next() {
            let n = if c.is_alphanumeric() || c == '_' { rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len()) } else { ["<=", ">=", "==", "!=", "&&", "||"].iter().find(|o| rest.starts_with(**o)).map_or(1, |o| o.len()) };
            words.push(&rest[..n]);
            rest = rest[n..].trim_start();
        }
        let mut at = 0;
        let v = self.level(&words, &mut at, 0).0;
        assert_eq!(at, words.len(), "{text}");
        v
    }

    fn level(&self, w: &[&str], at: &mut usize, n: usize) -> (i64, bool) {
        const LEVELS: [&[&str]; 7] = [&["||"], &["&&"], &["&"], &["==", "!="], &["<", "<=", ">", ">="], &["+", "-"], &["*"]];
        let fit = |v: i64, unsigned: bool| (if unsigned { v as u32 as i64 } else { v as i32 as i64 }, unsigned);
        if n == LEVELS.len() {
            let word = w[*at];
            *at += 1;
            return match word {
                "(" if ["int", "uint", "int32_t", "uint32_t"].contains(&w[*at]) && w[*at + 1] == ")" => {
                    let unsigned = w[*at].starts_with('u');
                    *at += 2;
                    fit(self.level(w, at, n).0, unsigned)
                }
                "(" => {
                    let v = self.level(w, at, 0);
                    assert_eq!(w[*at], ")", "{w:?}");
                    *at += 1;
                    v
                }
                "-" => fit(-self.level(w, at, n).0, false),
                "!" => ((self.level(w, at, n).0 == 0) as i64, false),
                _ if word.starts_with(|c: char| c.is_ascii_digit()) => {
                    let bare = word.trim_end_matches('U');
                    let v = bare.strip_prefix("0x").map_or_else(|| bare.parse().unwrap(), |h| i64::from_str_radix(h, 16).unwrap());
                    fit(v, bare != word || v > i32::MAX as i64)
                }
                _ => *self.vars.get(word).unwrap_or_else(|| panic!("no {word} in\n{}", self.b.text)),
            };
        }
        let mut a = self.level(w, at, n + 1);
        while let Some(op) = w.get(*at).filter(|o| LEVELS[n].contains(o)) {
            *at += 1;
            let b = self.level(w, at, n + 1);
            let unsigned = a.1 || b.1;
            let (x, y) = (fit(a.0, unsigned).0, fit(b.0, unsigned).0);
            let is = |b: bool| (b as i64, false);
            a = match *op {
                "||" => is(x != 0 || y != 0),
                "&&" => is(x != 0 && y != 0),
                "==" => is(x == y),
                "!=" => is(x != y),
                "<" => is(x < y),
                "<=" => is(x <= y),
                ">" => is(x > y),
                ">=" => is(x >= y),
                "&" => fit(x & y, unsigned),
                "+" => fit(x + y, unsigned),
                "-" => fit(x - y, unsigned),
                _ => fit(x * y, unsigned),
            };
        }
        a
    }
}

/// What `fixtures/pseudo_boxes.cpp` writes to `sink`, and whether it comes to an end.
fn writes(name: &str, n: i64, most: usize) -> (Vec<i64>, bool) {
    let mut out = vec![];
    let ends = !matches!((name, n), ("for_ever", _) | ("hangs", 3));
    match name {
        "either" => out.extend([if n < 4 { 1 } else { 2 }, 3]),
        "only" => out.extend((n == 5).then_some(1).into_iter().chain([3])),
        "unless" => out.extend(if n > 2 { vec![3] } else { vec![1, 4, 3] }),
        "both" => out.push(if n > 3 && n != 7 { 1 } else { 2 }),
        "one_of" => out.push(if n == 1 || n > 8 { 1 } else { 2 }),
        "times" => out.extend((0..n).chain([100])),
        "until" => out.extend((n.min(1)..=n).rev().chain([100])),
        "leaves" => out.extend(match n { ..0 => vec![1], 6 => vec![1, 2], _ => vec![1, 2, 3] }),
        "skips" => out.extend((0..n.min(5)).filter(|i| *i != 2).chain([100])),
        "choose" => out.extend(match n { 1 => vec![11, 100], 2 | 3 => vec![23, 100], 4 => vec![44, 55, 100], 5 => vec![55, 100], 6 => vec![66, 100], 7 => vec![77], 8 => vec![100], _ => vec![99, 100] }),
        "for_ever" => out.extend([1].into_iter().chain(n + 1..).take(most)),
        "hangs" => out.extend(if n == 3 { vec![1] } else { vec![1, 2] }),
        "never" => out.push(1),
        _ => unreachable!(),
    }
    (out, ends)
}

#[test]
fn the_boxes_lead_where_the_source_goes() {
    let names = ["either", "only", "unless", "both", "one_of", "times", "until", "leaves", "skips", "choose", "for_ever", "hangs", "never"];
    for (bits, f) in [64, 32].into_iter().filter_map(|bits| Some((bits, build("pseudo_boxes", bits)?))) {
        for debug in [true, false] {
            let book = Book::new(&f.path, debug, &Project::default());
            for name in names.iter().flat_map(|n| [n.to_string(), format!("{n}_slow")]) {
                let p = book.boxed(book.exports[&name]).unwrap();
                let b = p.boxes.as_ref().unwrap().as_ref().unwrap();
                if std::env::var("SHOW").is_ok_and(|s| name.contains(&s)) {
                    println!("//// {bits} {debug} {name}\n{}\n{}\n{:#?}", p.text, b.text, b.blocks);
                }
                whole(&p, &name);
                for n in -2..12 {
                    let mut w = Walk::new(b, n);
                    let ends = w.run(60);
                    let (mut found, mut meant) = ((w.out.clone(), ends), writes(name.trim_end_matches("_slow"), n, w.out.len()));
                    if !debug {
                        // Nobody says then that every write counts, and the text keeps other things in `sink` too.
                        // What is in it at the end is the same.
                        let last = |r: &mut (Vec<i64>, bool)| r.0 = r.0.last().copied().into_iter().filter(|_| r.1).collect();
                        (last(&mut found), last(&mut meant));
                    }
                    assert_eq!(found, meant, "{bits} bits, {name}({n}):\n{}\n{:?}\n{}", b.text, b.blocks, p.text);
                }
            }
        }
    }
}

/// Nothing is lost on the way from the text to the boxes, and all lines between them lead to one.
fn whole(p: &Pseudo, name: &str) {
    let b = p.boxes.as_ref().unwrap().as_ref().unwrap();
    let said = || format!("{name}:\n{}\n{:?}\n{}", b.text, b.blocks, p.text);
    let lines: Vec<&str> = b.text.lines().collect();
    assert!(b.text.ends_with('\n') && !b.blocks.is_empty(), "{}", said());
    // One box after the other, with an empty line between them and nowhere else but below the head.
    let mut next = 1;
    for (n, block) in b.blocks.iter().enumerate() {
        assert!(block.lines.start == next && !block.lines.is_empty(), "box {n} of {}", said());
        next = block.lines.end + 1;
        assert!(lines.get(next as usize - 2).is_none_or(|l| l.is_empty()), "below box {n} of {}", said());
        let empty = lines[block.lines.start as usize - 1..block.lines.end as usize - 1].iter().filter(|l| l.trim().is_empty()).count();
        assert!(empty <= usize::from(n == 0), "box {n} of {}", said());
        assert!(block.out.iter().all(|o| o.0 < b.blocks.len()), "box {n} of {}", said());
        let ways: Vec<Way> = block.out.iter().map(|o| o.1).collect();
        assert!(ways.is_empty() || ways == [Way::Always] || ways == [Way::Taken, Way::Falls] || ways.iter().all(|w| *w == Way::Case), "box {n} of {}", said());
        // Every one but the first is led to.
        assert!(n == 0 || b.blocks.iter().any(|from| from.out.iter().any(|o| o.0 == n)), "box {n} of {}", said());
        let last = lines[block.lines.start as usize - 1..block.lines.end as usize - 1].iter().rfind(|l| !l.trim().is_empty()).unwrap();
        assert!(!last.contains("goto ") || last.contains('"'), "box {n} of {}", said());
    }
    assert_eq!(next as usize, lines.len() + 2, "{}", said());
    // The marks are in order and each is one of the words.
    let mut end = 0;
    for m in &b.marks {
        assert!(m.range.start >= end && m.range.end as usize <= b.text.len() && !b.text[m.range.start as usize..m.range.end as usize].contains('\n'), "{m:?} of {}", said());
        end = m.range.end;
    }
    // What calls, and what is written to memory or returned, is in both.
    let of = |marks: &[Mark], text: &str| -> std::collections::BTreeSet<u64> {
        marks.iter().filter(|m| m.kind == Kind::Function || matches!(&text[m.range.start as usize..m.range.end as usize], "return" | "if" | "switch")).filter_map(|m| m.at).collect()
    };
    let (old, new) = (of(&p.marks, &p.text), of(&b.marks, &b.text));
    assert!(old.is_subset(&new), "{:X?} is missing in {}", old.difference(&new).collect::<Vec<_>>(), said());
}

/// Over functions that nobody wrote for this. Says too what the boxes cost.
/// `LIBRARIES="ntdll" EACH=500 cargo test --release --test pseudo boxes_of_real -- --nocapture`.
#[test]
fn boxes_of_real_functions() {
    let each = std::env::var("EACH").map_or(60, |n| n.parse().unwrap());
    let names = std::env::var("LIBRARIES").unwrap_or("kernel32 msvcrt C:/Windows/SysWOW64/user32.dll".into());
    for name in names.split(' ') {
        let book = Book::new(&Path::new(r"C:\Windows\System32").join(name).with_extension("dll"), false, &Project::default());
        let starts = &book.know.starts;
        let some: Vec<u64> = starts.iter().copied().step_by((starts.len() / each).max(1)).collect();
        let done = on_all(some.len(), |i| {
            let plain = || DECOMPILER.decompile(&book.known(), some[i], &Limits { time: Duration::from_secs(60), ..Default::default() }, &Token::default());
            // The first time a page of the library is read costs the most, and neither of the two is to pay it.
            _ = plain();
            let timed = |f: &dyn Fn() -> Result<Pseudo, String>| {
                let start = Instant::now();
                (f(), start.elapsed())
            };
            let boxed = || book.boxed(some[i]);
            let ((plain, first), (boxed, second)) = if i % 2 == 0 { (timed(&plain), timed(&boxed)) } else { let b = timed(&boxed); (timed(&plain), b) };
            let (Ok(plain), Ok(boxed)) = (plain, boxed) else { return None };
            // The text is the same whether it is printed a second time or not.
            assert!(plain.boxes.is_none() && plain.text == boxed.text && plain.marks == boxed.marks, "{:X}", some[i]);
            let b = match boxed.boxes.as_ref().unwrap() {
                Ok(b) => b,
                Err(why) => panic!("{:X}: {why}", some[i]),
            };
            whole(&boxed, &format!("{name} {:X}", some[i]));
            let size = |p: &Pseudo| serde_json::to_string(p).unwrap().len();
            Some((first, second, size(&plain), size(&boxed), b.blocks.len()))
        });
        let done: Vec<_> = done.into_iter().flatten().collect();
        assert!(done.len() * 50 >= some.len() * 48, "{name}: only {} of {}", done.len(), some.len());
        let sum = |f: &dyn Fn(&(Duration, Duration, usize, usize, usize)) -> f64| done.iter().map(f).sum::<f64>();
        let (a, b) = (sum(&|d| d.0.as_secs_f64()), sum(&|d| d.1.as_secs_f64()));
        let (x, y) = (sum(&|d| d.2 as f64), sum(&|d| d.3 as f64));
        println!("{name}: {} functions, {} boxes, {a:.2} s without and {b:.2} s with them ({:+.1} %), {:.0} and {:.0} KB", done.len(), sum(&|d| d.4 as f64), (b / a - 1.0) * 100.0, x / 1024.0, y / 1024.0);
    }
}
/// The text says nothing of the instructions that a branch leads to where they only get a call ready. They are on the
/// way all the same.
#[test]
fn a_variable_is_known_behind_code_that_the_text_leaves_out() {
    let Some(f) = build("pseudo_ui", 64) else { return };
    let book = Book::new(&f.path, false, &Project::default());
    let (at, known) = (book.exports["kept_behind"], book.known());
    let p = book.pseudo("kept_behind");
    let mut code = vec![0; (known.end(at) - at) as usize];
    let len = known.bytes(at, &mut code);
    let insns: Vec<_> = iced_x86::Decoder::with_ip(64, &code[..len], at, 0).into_iter().take_while(|i| !i.is_invalid()).collect();
    let compared = insns.iter().rfind(|i| i.mnemonic() == iced_x86::Mnemonic::Cmp && i.op_kind(1) != iced_x86::OpKind::Register && i.immediate(1) == 3 && i.ip() > insns[0].ip()).unwrap();
    let place = p.text.find(" != 3").unwrap_or_else(|| panic!("{}", p.text));
    let Some(Means::Variable(var)) = p.marks.iter().find(|m| m.range.end as usize == place).map(|m| m.means.clone()) else { panic!("{}", p.text) };
    let all: Vec<_> = insns.iter().map(|i| format!("{:X} {i}", i.ip())).collect();
    let there = Flow::new(&p, at, known.end(at), &known).kept(&p, var, compared.ip());
    // What is returned may have been copied to another one just before, and is in both then.
    let copy = insns.iter().rfind(|i| i.ip() < compared.ip() && i.mnemonic() == iced_x86::Mnemonic::Mov && i.op1_register() == compared.op0_register());
    let right = [Some(compared.op0_register()), copy.map(|i| i.op0_register())];
    assert!(right.iter().flatten().any(|r| there == Ok(Kept::Register(*r))), "{there:?} at {compared}\n{}\n{}", p.text, all.join("\n"));
}
