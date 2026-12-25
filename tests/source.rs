//! Texts tied to programs: lines, inlined functions and variables of small programs with known
//! source, definitions in SDK headers, and what may be opened at all.
#![cfg(windows)]
mod common;
#[path = "source/definitions.rs"]
mod definitions;
#[path = "source/hostile.rs"]
mod hostile;
#[path = "source/says.rs"]
mod says;

use hexed::{
    core::{buffer::Snapshot, jobs::Token},
    re::{
        evidence,
        know::Locals,
        image::{self, Image},
        source::{Definition, FileId, From, Headers, Lines, Place as Found, Roots, Text, Why, definition, find},
        sym::{Options, debug},
        types::{Kind, Prim, Type, Types, parse, read, win32},
    },
};
use common::{Fixture, Run, hit};
use hexed::dbg::{self, Breakpoint, Command as Do, Enter, Place, Status, View};
use iced_x86::{Decoder, FlowControl};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

/// One build of the fixture.
struct Built {
    what: &'static str,
    path: PathBuf,
    image: Arc<Image>,
    snap: Snapshot,
    lines: Lines,
    /// `// @name` in the sources, to file and line.
    marks: HashMap<String, (FileId, u32)>,
    /// What variables hold when a marked line begins: name and any of several values.
    values: HashMap<String, Vec<(String, Vec<f64>)>>,
    types: Types,
    optimised: bool,
    rust: bool,
    bits: u32,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn open(path: &Path) -> (Arc<Image>, Snapshot, Lines) {
    let data = fs::read(path).unwrap();
    let image = Arc::new(image::parse(&data).unwrap());
    let snap = Snapshot::from_vec(data);
    let pdb = path.with_file_name(debug::wanted(&snap, &image).expect("names a PDB").name);
    let lines = Lines::open(&pdb, &snap, &image, &Token::default()).unwrap();
    (image, snap, lines)
}

fn cl(bits: u32) -> Option<Command> {
    let mut c = cc::windows_registry::find(if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" }, "cl.exe")?;
    c.arg("/nologo");
    Some(c)
}

/// The program `<what>.exe` that a command makes of some fixtures in the folder it runs in, unless it is
/// there from an earlier time. `None` without a command.
fn made(what: &str, sources: &[&str], command: impl FnOnce() -> Option<Command>) -> Option<PathBuf> {
    let text: Vec<Vec<u8>> = sources.iter().map(|s| fs::read(fixtures().join(s)).unwrap()).collect();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("source-{:08x}-{what}", crc32fast::hash(&text.concat())));
    let _turn = (!dir.exists()).then(common::turn);
    if !dir.exists() {
        // Built elsewhere and moved into place, so that half a program is never looked at.
        let work = dir.with_extension(std::process::id().to_string());
        fs::create_dir_all(&work).unwrap();
        let out = command()?.current_dir(&work).output().ok()?;
        assert!(out.status.success(), "cannot build {what}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        common::into_place(&work, &dir);
    }
    Some(dir.join(format!("{what}.exe")))
}

/// One instruction on, or past a call. The engine's own step over a call waits for the stack to be as
/// before, which it never is after the helper that makes room for `_alloca` in x86 code.
fn over(bits: u32, r: &Run, v: &View) -> Arc<View> {
    let ip = v.ip().unwrap();
    let mut code = [0; 15];
    r.session.memory().read(ip, &mut code);
    let i = Decoder::with_ip(bits, &code, ip, 0).decode();
    r.next(if matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) { Do::RunTo(i.next_ip()) } else { Do::StepInto })
}

/// A value and its type, with `None` for each byte that nobody knows.
type Value = (Type, Vec<Option<u8>>);

/// What a path such as `->pair[1].x` leads to from a value, `None` over a pointer that is not known.
fn inside(types: &Types, (mut ty, mut bytes): Value, path: &str, read: &dyn Fn(u64, &mut [u8]) -> bool) -> Option<Value> {
    /// Also a member of a base class, or of a union without a name.
    fn member(types: &Types, ty: &Type, name: &str) -> Option<(u64, Type)> {
        let Type::Named(n) = types.strip(ty) else { panic!("{name} of {ty:?}") };
        let (Kind::Struct(f) | Kind::Union(f)) = &types.get(n)?.kind else { return None };
        let own = f.iter().find(|f| &*f.name == name).map(|f| (f.offset as u64, f.ty.clone()));
        own.or_else(|| f.iter().filter(|f| matches!(types.strip(&f.ty), Type::Named(_))).find_map(|f| member(types, &f.ty, name).map(|(at, ty)| (at + f.offset as u64, ty))))
    }
    for part in path.split(['.', '[', '-', '>']).filter(|p| !p.is_empty()) {
        // Through a pointer, as the compiler makes one of some arguments, and of references.
        while let Type::Pointer(to) = types.strip(&ty).clone() {
            let at = bytes.iter().rev().try_fold(0, |a, b| Some(a << 8 | (*b)? as u64))?;
            let mut there = vec![0; types.size_of(&to) as usize];
            assert!(read(at, &mut there), "{path} leads to {at:x}");
            (ty, bytes) = (*to, there.into_iter().map(Some).collect());
        }
        let (at, inner) = match types.strip(&ty) {
            Type::Array(each, _) => (part.trim_end_matches(']').parse::<u64>().ok()? * types.size_of(each), (**each).clone()),
            _ => member(types, &ty, part).unwrap_or_else(|| panic!("no {part} in {ty:?}")),
        };
        let len = types.size_of(&inner) as usize;
        (ty, bytes) = (inner, bytes.get(at as usize..at as usize + len)?.to_vec());
    }
    Some((ty, bytes))
}

impl Built {
    /// `None` without a compiler for it.
    fn new(what: &'static str, rust: bool, bits: u32, optimised: bool) -> Option<Self> {
        let sources: &[&str] = if rust { &["source.rs"] } else { &["source.cpp", "source_other.cpp", "source_shared.h"] };
        let path = made(what, sources, || {
            let mut c;
            if rust {
                c = Command::new("rustc");
                c.args(["-g", "--edition", "2024", "-o", &format!("{what}.exe")]).args(if optimised { &["-O"][..] } else { &[] });
            } else {
                c = cl(bits)?;
                c.args(["/GS-", "/EHsc", "/MT", "/std:c++17", "/Zi", &format!("/Fe:{what}.exe")]);
                c.args(if optimised { &["/O2", "/Oy"][..] } else { &["/Od"] });
            }
            c.args(sources.iter().filter(|s| !s.ends_with(".h")).map(|s| fixtures().join(s)));
            if !rust {
                c.args(["/link", "/INCREMENTAL:NO", "/OPT:NOICF"]);
            }
            Some(c)
        })?;
        let (image, snap, lines) = open(&path);
        let loaded = debug::load(&snap, &image, Some(&path), &Options::default(), &Token::default());
        let types = Types { libs: vec![loaded.types.expect("types")] };
        let (mut marks, mut values) = (HashMap::new(), HashMap::new());
        for name in sources {
            let file = lines.file(fixtures().join(name).to_str().unwrap()).unwrap_or_else(|| panic!("{name} is not in {what}"));
            for (n, line) in fs::read_to_string(fixtures().join(name)).unwrap().lines().enumerate() {
                if let Some((_, mark)) = line.split_once("; // @").or_else(|| line.split_once(" // @")) {
                    let mut words = mark.split_whitespace();
                    let mark = words.next().unwrap().to_string();
                    let value = |w: &str| w.split_once('=').map(|(n, v)| (n.to_string(), v.split('|').map(|v| v.parse().unwrap()).collect())).unwrap();
                    values.insert(mark.clone(), words.map(value).collect());
                    assert!(marks.insert(mark, (file, n as u32 + 1)).is_none(), "{line}");
                }
            }
        }
        Some(Self { what, path, image, snap, lines, marks, values, types, optimised, rust, bits })
    }
}

static ALL: LazyLock<Vec<Built>> = LazyLock::new(|| {
    let kinds = [("fast64", false, 64, true), ("slow64", false, 64, false), ("fast32", false, 32, true), ("slow32", false, 32, false), ("rfast", true, 64, true), ("rslow", true, 64, false)];
    let all: Vec<Built> = kinds.into_iter().filter_map(|(what, rust, bits, fast)| Built::new(what, rust, bits, fast).or_else(|| { eprintln!("NOT TESTED: {what}, because there is no compiler for it"); None })).collect();
    assert!(all.iter().any(|b| !b.rust && b.bits == 64), "the x64 compiler");
    all
});

impl Built {
    fn mark(&self, name: &str) -> (FileId, u32) {
        *self.marks.get(name).unwrap_or_else(|| panic!("no line is marked {name}"))
    }
    /// The mark of a line, or its number.
    fn named(&self, file: FileId, line: u32) -> String {
        self.marks.iter().find(|m| *m.1 == (file, line)).map_or(format!("{}:{line}", self.lines.files()[file as usize]), |m| m.0.clone())
    }
    /// The marks of the lines around an instruction, innermost first.
    fn stack(&self, rva: u32) -> Vec<String> {
        self.lines.at(rva).map_or(vec![], |a| a.levels.iter().map(|l| self.named(l.file, l.line)).collect())
    }
    /// Offsets of the instructions in some code.
    fn instructions(&self, range: &Range<u32>) -> Vec<u32> {
        let mut code = vec![0; range.len()];
        assert_eq!(evidence::bytes(&self.image, &self.snap, self.image.base + range.start as u64, &mut code), code.len());
        Decoder::with_ip(self.bits, &code, range.start as u64, 0).into_iter().map(|i| i.ip() as u32).collect()
    }
}

#[test]
fn marked_lines_are_where_the_source_says() {
    for b in ALL.iter() {
        for (name, &(file, line)) in &b.marks {
            let what = format!("{name} in {}", b.what);
            let places = b.lines.of(file, line);
            // Unoptimised, every statement has code. The compiler for Rust joins a last expression with the brace.
            assert!(b.optimised || !places.is_empty(), "{what} has no code");
            let own = name.split('_').next().unwrap();
            let function = match own {
                "header" => "from_header",
                "other" => "other_shared",
                own => own,
            };
            for p in &places {
                assert!(p.function.contains(function), "{what} is in {}", p.function);
                assert!(!p.entries.is_empty() && p.entries.iter().all(|e| p.ranges.iter().any(|r| r.contains(e))), "{what}: {p:x?}");
                for r in &p.ranges {
                    for at in b.instructions(r) {
                        let levels = b.lines.at(at).unwrap().levels;
                        let level = levels.iter().position(|l| l.function == p.function && (l.file, l.line) == (file, line));
                        let level = level.unwrap_or_else(|| panic!("{what} at {at:x}: {levels:?}"));
                        let stay = b.lines.statement(at, level, false);
                        assert!(p.ranges.iter().all(|r| stay.iter().any(|s| s.start <= r.start && r.end <= s.end)), "{what} at {at:x}: {stay:x?} {p:x?}");
                    }
                }
            }
            let of = |inlined| places.iter().filter(|p| p.inlined == inlined).count();
            match own {
                "twice" => assert_eq!(of(false), 3, "{what}: one for each type"),
                "inner" | "outer" if b.optimised || b.rust => {
                    assert_eq!(of(true), if own == "outer" && !b.rust { if name == "outer_last" { 0 } else { 2 } } else if b.rust { 2 } else { 3 }, "{what}: {places:x?}");
                }
                "header" => assert_eq!((of(false), of(true)), (2, if b.optimised { 2 } else { 0 }), "{what}"),
                _ => {}
            }
        }
    }
}

#[test]
fn inlined_code_knows_everyone_above_it() {
    for b in ALL.iter().filter(|b| b.optimised) {
        let mut seen = vec![];
        for p in b.lines.of(b.mark("inner_second").0, b.mark("inner_second").1).iter().filter(|p| p.inlined) {
            let at = b.lines.at(p.entries[0]).unwrap();
            let names: Vec<&str> = at.levels.iter().map(|l| l.function.trim_start_matches("source::")).collect();
            if names.len() == 3 {
                assert_eq!(names, ["inner", "outer", "inlines"]);
                seen.push(b.stack(p.entries[0]));
            }
        }
        seen.sort();
        assert_eq!(seen, [["inner_second", "outer_calls", "inlines_a"], ["inner_second", "outer_calls", "inlines_b"]], "{}", b.what);

        // On the first instruction of an inlined call one stands before it, and can go in or over.
        let (file, line) = b.mark("inlines_a");
        let places = b.lines.of(file, line);
        let start = places[0].entries[0];
        let at = b.lines.at(start).unwrap();
        assert_eq!((at.begins, b.stack(start)), (1, vec!["outer_first".into(), "inlines_a".into()]), "{}", b.what);
        let (over, into) = (b.lines.statement(start, 1, false), b.lines.statement(start, 1, true));
        assert!(over.iter().any(|r| r.contains(&start)) && !into.iter().any(|r| r.contains(&start)), "{over:x?} {into:x?}");
        // The call covers every line of what is inlined into it and nothing of the other call.
        let inner = b.lines.of(b.mark("inner_second").0, b.mark("inner_second").1);
        let covered: Vec<bool> = inner.iter().filter(|p| b.stack(p.entries[0]).contains(&"inlines_a".into()) || b.stack(p.entries[0]).contains(&"inlines_b".into())).map(|p| over.iter().any(|r| r.contains(&p.entries[0]))).collect();
        assert_eq!(covered.iter().filter(|c| **c).count(), 1, "{covered:?}");
    }
}

/// The same questions to the reader that Visual Studio uses, through a tool that may be installed.
#[test]
fn lines_agree_with_dia() {
    let there = Command::new("llvm-symbolizer").arg("--version").output().is_ok_and(|o| o.status.success());
    if !there {
        return eprintln!("NOT TESTED: comparison of lines, because llvm-symbolizer is not installed");
    }
    for b in ALL.iter() {
        let own: Vec<FileId> = b.marks.values().map(|m| m.0).collect();
        let mut starts: Vec<Range<u32>> = own.iter().flat_map(|&f| b.lines.coded(f).into_iter().flat_map(move |l| b.lines.of(f, l)).filter(|c| !c.inlined).flat_map(|c| c.ranges)).collect();
        starts.sort_by_key(|r| r.start);
        starts.dedup();
        let asked: Vec<u32> = starts.iter().flat_map(|r| b.instructions(r)).collect();
        assert!(asked.len() > 200, "{}", asked.len());
        let mut child = Command::new("llvm-symbolizer").args(["--dia", "--relative-address", "--inlines", "--output-style=LLVM"]).arg(format!("--obj={}", b.path.display())).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut to = child.stdin.take().unwrap();
        let text: String = asked.iter().map(|a| format!("0x{a:x}\n")).collect();
        let write = std::thread::spawn(move || to.write_all(text.as_bytes()).unwrap());
        let out = child.wait_with_output().unwrap();
        write.join().unwrap();
        let out = String::from_utf8_lossy(&out.stdout).replace('\r', "");
        let mut wrong = vec![];
        let short = |path: &str| path.rsplit(['/', '\\']).next().unwrap().to_lowercase();
        for (&a, theirs) in asked.iter().zip(out.split("\n\n")) {
            // Function and `file:line:column` in turn.
            let theirs: Vec<(String, u32)> = theirs.trim().lines().skip(1).step_by(2).map(|l| {
                let mut parts = l.rsplitn(3, ':');
                let line = parts.nth(1).unwrap().parse().unwrap();
                (short(parts.next().unwrap()), line)
            }).collect();
            let ours: Vec<(String, u32)> = b.lines.at(a).map_or(vec![], |at| at.levels.iter().map(|l| (short(&b.lines.files()[l.file as usize]), l.line)).collect());
            // An opening brace without code of its own: they name it, we name the line that has the code.
            let brace = b.lines.at(a - 1).is_none() && ours[0].1 == theirs[0].1 + 1;
            if ours != theirs && !brace {
                wrong.push(format!("{a:x}: ours {ours:?}, theirs {theirs:?}"));
            }
        }
        println!("{}: {} instructions, {} differ", b.what, asked.len(), wrong.len());
        assert!(wrong.is_empty(), "{}\n{}", b.what, wrong[..wrong.len().min(20)].join("\n"));
    }
}

impl Built {
    fn fixture(&self) -> Fixture {
        Fixture { path: self.path.clone(), name: format!("{}.exe", self.what), exports: HashMap::new() }
    }

    /// The value of `copy.x` in the function at `level`, `None` if it is not kept at this instruction.
    fn value(&self, r: &Run, v: &View, level: usize, path: &str) -> Option<f64> {
        let base = v.modules[0].base;
        let name = path.split(['.', '[']).next().unwrap();
        let var = self.lines.variables((v.ip().unwrap() - base) as u32).into_iter().find(|v| v.name == name && v.level == level)?;
        let register = |n: &str| v.registers.iter().find(|r| r.name == n).map(|r| r.value);
        // What the compiler is not sure of is not shown as a fact.
        if var.parts.iter().any(|p| p.maybe) {
            return None;
        }
        let read = |at, out: &mut [u8]| r.session.memory().read(at, out) == out.len();
        let (ty, bytes) = inside(&self.types, (var.ty.clone(), var.bytes(base, register, read)), &path[name.len()..], &read)?;
        let b: Vec<u8> = bytes.into_iter().collect::<Option<_>>()?;
        Some(match (self.types.strip(&ty), b.len()) {
            (Type::Prim(Prim::Float(8)), _) => f64::from_le_bytes(b.try_into().unwrap()),
            (_, 4) => i32::from_le_bytes(b.try_into().unwrap()) as f64,
            (_, 8) => i64::from_le_bytes(b.try_into().unwrap()) as f64,
            t => panic!("{t:?}"),
        })
    }
}

/// Runs each program with a breakpoint on every marked line, and looks at every variable whose value
/// there follows from the source.
#[test]
fn variables_are_right_or_not_there() {
    for b in ALL.iter() {
        let mut points: Vec<u32> = b.marks.values().flat_map(|&(f, l)| b.lines.of(f, l)).flat_map(|c| c.entries).collect();
        points.sort_unstable();
        points.dedup();
        let f = b.fixture();
        let r = Run::new(&f, "", points.iter().map(|&p| Breakpoint::at(Place::Module(f.name.clone(), p as u64))).collect());
        let mut v = r.first();
        let (mut kept, mut gone, mut wrong) = (0, BTreeSet::new(), vec![]);
        while v.alive() {
            assert!(hit(&v).is_some(), "{:?}", v.status);
            let rva = (v.ip().unwrap() - v.modules[0].base) as u32;
            for (level, mark) in b.stack(rva).into_iter().enumerate() {
                let Some(values) = b.values.get(&mark).filter(|_| b.lines.of(b.marks[&mark].0, b.marks[&mark].1).iter().any(|c| c.entries.contains(&rva))) else { continue };
                for (path, right) in values {
                    match b.value(&r, &v, level, path) {
                        Some(n) if right.contains(&n) => kept += 1,
                        // What this compiler itself calls by the name: `total` before a constant is added
                        // that it worked out ahead, `wide` before a sum that it has put off.
                        Some(41.0) if b.what == "fast64" && mark == "inlines_touch" => {}
                        Some(120259084288.0) if b.what == "fast64" && mark == "variables_last" => {}
                        Some(n) => wrong.push(format!("{path} at {mark} ({rva:x}) is {n} and not {right:?}")),
                        None => drop(gone.insert(format!("{path} at {mark}"))),
                    }
                }
            }
            v = r.next(Do::Continue);
        }
        assert_eq!(r.end(), if b.rust { 503 } else { 654 }, "{}", b.what);
        println!("{}: {kept} values right, {} not kept: {gone:?}", b.what, gone.len());
        assert!(wrong.is_empty(), "{}: {wrong:#?}", b.what);
        assert!(b.optimised || gone.is_empty(), "{}: {gone:?}", b.what);
    }
}

/// Every argument at every instruction of a function, also while its frame is built and taken down.
#[test]
fn arguments_are_right_at_every_instruction() {
    let known = |function: &str| -> &[(&str, &[f64])] {
        match function {
            "variables" => &[("first", &[2.0]), ("second", &[2.5]), ("third.x", &[3.0]), ("third.far_away", &[5.0]), ("fourth.y", &[4.0]), ("unused", &[9.0]), ("text.length", &[4.0])],
            "across" => &[("n", &[1.0])],
            "room" => &[("n", &[3.0])],
            "inlines" => &[("n", &[5.0])],
            "branches" => &[("n", &[1.0, 5.0])],
            "loops" => &[("n", &[10.0])],
            _ => &[("mine.more", &[8.0]), ("far_one.y", &[4.0]), ("n", &[1.0])],
        }
    };
    for b in ALL.iter() {
        for function in ["variables", "across", "room", "inlines", "branches", "loops", "owns"] {
            let mark = b.marks.keys().filter(|m| m.starts_with(&format!("{function}_"))).find_map(|m| b.lines.of(b.marks[m].0, b.marks[m].1).first().map(|c| c.entries[0]));
            let Some(start) = mark.and_then(|at| b.lines.function(at)).map(|f| f.1.start) else { continue };
            let f = b.fixture();
            let r = Run::new(&f, "", vec![Breakpoint { once: true, ..Breakpoint::at(Place::Module(f.name.clone(), start as u64)) }]);
            let mut v = r.first();
            let (mut steps, mut kept, mut missing) = (0, 0, BTreeSet::new());
            loop {
                let rva = (v.ip().unwrap() - v.modules[0].base) as u32;
                let Some(level) = b.lines.function(rva).filter(|f| f.1.start == start).and_then(|_| b.lines.at(rva)).map(|a| a.levels.len() - 1) else { break };
                for (name, right) in known(function) {
                    let own = name.split('.').next().unwrap();
                    if !b.lines.variables(rva).iter().any(|v| v.name == own && v.level == level) {
                        continue;
                    }
                    match b.value(&r, &v, level, name) {
                        Some(n) => {
                            assert!(right.contains(&n), "{}: {name} in {function} at {rva:x} is {n}: {:?}", b.what, b.lines.variables(rva));
                            kept += 1;
                        }
                        None => drop(missing.insert(format!("{rva:x} {name}"))),
                    }
                }
                steps += 1;
                if steps > 300 {
                    break;
                }
                v = over(b.bits, &r, &v);
            }
            r.session.send(Do::Stop);
            r.end();
            println!("{} {function}: {steps} steps, {kept} values, missing {missing:?}", b.what);
            assert!(steps > 8);
        }
    }
}

/// Step by line, as the engine does it or, to compare, with single steps inside the ranges and over
/// calls. Gives the marks of the lines it stops on.
fn follow(b: &Built, function: &str, into: bool) -> Vec<String> {
    let [ours, slow] = [true, false].map(|engine| walk(b, function, into, engine));
    assert_eq!(ours, slow, "{} {function}", b.what);
    ours
}
fn walk(b: &Built, function: &str, into: bool, engine: bool) -> Vec<String> {
    let any = b.marks.iter().filter(|m| m.0.starts_with(&format!("{function}_"))).find_map(|m| b.lines.of(m.1.0, m.1.1).into_iter().find(|c| !c.inlined)).unwrap();
    let start = b.lines.function(any.entries[0]).unwrap().1.start;
    let f = b.fixture();
    let r = Run::new(&f, "", vec![Breakpoint { once: true, ..Breakpoint::at(Place::Module(f.name.clone(), b.lines.ready(start).unwrap() as u64)) }]);
    let mut v = r.first();
    let base = v.modules[0].base;
    let (mut out, mut depth): (Vec<String>, _) = (vec![], 1);
    'lines: loop {
        let at = (v.ip().unwrap() - base) as u32;
        let Some(here) = b.lines.at(at).filter(|_| b.lines.function(at).is_some_and(|f| f.1.start == start)) else { break };
        // Into an inlined call without moving, else past it.
        let level = if into { 0 } else { here.over(depth) };
        depth = here.levels.len() - level;
        out.push(b.named(here.levels[level].file, here.levels[level].line));
        let stay = b.lines.statement(at, level, into);
        assert!(stay.iter().any(|r| r.contains(&at)), "{at:x} {stay:x?}");
        loop {
            v = if engine { r.next(within(base, &stay, None)) } else { over(b.bits, &r, &v) };
            let at = v.ip().unwrap().wrapping_sub(base) as u32;
            if !v.alive() || out.len() > 500 {
                break 'lines;
            }
            if engine || !stay.iter().any(|r| r.contains(&at)) {
                break;
            }
        }
    }
    r.session.send(Do::Stop);
    r.end();
    out
}

fn within(base: u64, stay: &[Range<u32>], into: Option<Enter>) -> Do {
    Do::StepWithin { ranges: stay.iter().map(|r| base + r.start as u64..base + r.end as u64).collect(), into }
}

/// Into a function that has a source, and past one that has none.
#[test]
fn stepping_into_a_call() {
    for b in ALL.iter().filter(|b| !b.rust && !b.optimised) {
        // Its lines are asked for while the program is held, in the debug loop.
        let (_, _, lines) = open(&b.path);
        let lines = Arc::new(lines);
        for (mark, name) in [("across_call", Some("touch")), ("shared_calls", Some("from_header")), ("room_alloca", None), ("catches_first", None)] {
            let (file, line) = b.mark(mark);
            let at = b.lines.of(file, line)[0].entries[0];
            let f = b.fixture();
            let r = Run::new(&f, "", vec![Breakpoint { once: true, ..Breakpoint::at(Place::Module(f.name.clone(), at as u64)) }]);
            let base = r.first().modules[0].base;
            let theirs = lines.clone();
            // The compiler's own helpers have lines too, of files that are not here.
            let ready = move |va: u64| {
                let first = theirs.ready(u32::try_from(va.checked_sub(base)?).ok()?)?;
                let file = theirs.at(first)?.levels[0].file;
                Path::new(&theirs.source(file).path).is_file().then_some(base + first as u64)
            };
            let v = r.next(within(base, &b.lines.statement(at, 0, true), Some(Enter(Arc::new(ready)))));
            assert_eq!(v.status, Status::Stopped(dbg::Reason::Step), "{}", b.what);
            let now = (v.ip().unwrap() - base) as u32;
            let function = b.lines.function(now).unwrap();
            match name {
                Some(name) => assert!(function.0.contains(name) && b.lines.ready(function.1.start) == Some(now), "{} {mark}: {now:x} in {}", b.what, function.0),
                None => assert!(b.lines.at(now).unwrap().levels[0].line > line && mark.starts_with(&*function.0), "{} {mark}: {}", b.what, function.0),
            }
            r.session.send(Do::Stop);
            r.end();
        }
    }
}

#[test]
fn stepping_by_line_follows_the_source() {
    for b in ALL.iter() {
        let marked = |v: Vec<String>| -> Vec<String> { v.into_iter().filter(|m| !m.contains(':')).collect() };
        let functions: &[(&str, &[&str])] = &[
            ("inlines", &["first", "a", "b", "touch", "last"]),
            ("branches", &["if", "no", "no_touch", "switch", "one", "last"]),
            ("across", &["first", "call", "before", "after", "last", "return"]),
            ("room", &["alloca", "store", "touch", "last"]),
            ("variables", &["first", "local", "wide", "pair", "many", "after_many", "after_pair", "ratio", "touch_ratio", "block", "in_block", "text", "block_last", "copy", "copy_x", "touch_copy", "touch_first", "last"]),
        ];
        for (function, lines) in functions {
            if !b.marks.keys().any(|m| m.starts_with(&format!("{function}_"))) {
                continue;
            }
            let right: Vec<String> = lines.iter().map(|l| format!("{function}_{l}")).filter(|m| b.marks.contains_key(m)).collect();
            let seen = marked(follow(b, function, false));
            println!("{} {function}: {seen:?}", b.what);
            if !b.optimised {
                assert_eq!(seen, right, "{}", b.what);
            }
            assert!(seen.iter().all(|m| m.starts_with(function)), "{}: {seen:?}", b.what);
            // However the compiler moved it about, every line with code that has to run does run.
            for m in right.iter().filter(|m| !b.lines.of(b.marks[*m].0, b.marks[*m].1).is_empty() && *m != "branches_no" && *m != "branches_no_touch") {
                assert!(seen.contains(m), "{}: {m} is not in {seen:?}", b.what);
            }
        }
        let loops = marked(follow(b, "loops", false));
        let count = |m: &str| loops.iter().filter(|l| *l == m).count();
        println!("{} loops: {}", b.what, loops.len());
        assert_eq!((count("loops_touch"), count("loops_square"), count("loops_one_line"), count("loops_after")), (10, 10, 1, 1), "{}: {loops:?}", b.what);
        if !b.optimised {
            let mut right = vec!["loops_first", "loops_for"];
            (0..10).for_each(|_| right.extend(["loops_square", "loops_touch", "loops_sum", "loops_for"]));
            right.extend(["loops_one_line", "loops_after", "loops_last"]);
            assert_eq!(loops, right, "{}", b.what);
        }
        let into = follow(b, "inlines", true);
        println!("{} into inlines: {into:?}", b.what);
        if b.optimised || b.rust {
            for m in ["outer_first", "inner_first", "inner_second", "inner_third"] {
                assert!(into.iter().filter(|l| *l == m).count() >= 2, "{}: {m} is not twice in {into:?}", b.what);
            }
        }
    }
}

/// What a loop counts, at every round.
#[test]
fn locals_follow_a_loop() {
    for b in ALL.iter() {
        let (file, line) = b.mark("loops_touch");
        let f = b.fixture();
        let points = b.lines.of(file, line).into_iter().flat_map(|c| c.entries).map(|p| Breakpoint::at(Place::Module(f.name.clone(), p as u64))).collect();
        let r = Run::new(&f, "", points);
        let mut v = r.first();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for round in 0..10 {
            let rva = (v.ip().unwrap() - v.modules[0].base) as u32;
            let level = b.lines.at(rva).unwrap().levels.len() - 1;
            for (name, right) in [("n", 10), ("i", round), ("square", round * round), ("sum", (0..round).map(|i| i * i).sum())] {
                if let Some(n) = b.value(&r, &v, level, name) {
                    assert_eq!(n, right as f64, "{}: {name} in round {round}", b.what);
                    *seen.entry(name).or_default() += 1;
                }
            }
            v = r.next(Do::Continue);
        }
        r.session.send(Do::Stop);
        r.end();
        println!("{}: {seen:?}", b.what);
        assert!(b.optimised || ["n", "i", "square", "sum"].iter().all(|n| seen.get(n) == Some(&10)), "{}: {seen:?}", b.what);
    }
}

/// The slots of a frame, which names in the listing and on the stack are made from, against where the
/// same variables are at an instruction.
#[test]
fn slots_of_a_frame_are_those_of_its_variables() {
    for b in ALL.iter().filter(|b| !b.optimised) {
        for mark in ["variables_first", "loops_first", "owns_first", "room_store"] {
            let Some(&(file, line)) = b.marks.get(mark) else { continue };
            let function = mark.split('_').next().unwrap();
            let start = b.lines.function(b.lines.of(file, line)[0].entries[0]).unwrap().1.start;
            let slots = b.lines.slots(b.image.base + start as u64);
            println!("{} {function}: {slots:?}", b.what);
            // On x64 the caller hands over the address of a structure of this size.
            if b.what == "slow64" && function == "variables" {
                assert!(slots.contains(&(24, "third".into(), "Point *".into())), "{slots:?}");
            }
            assert!(!slots.is_empty() && slots.windows(2).all(|w| w[0].0 < w[1].0), "{}: {slots:?}", b.what);
            // On entry the stack pointer is at the return address, so an argument on x86 is read there.
            if b.bits == 32 && function == "loops" {
                assert!(slots.iter().any(|s| s.0 == 4 && s.1 == "n"), "{slots:?}");
            }
            if function == "loops" {
                assert!(["n", "sum", "square"].iter().all(|n| slots.iter().any(|s| s.1 == *n && s.2.contains("int"))), "{slots:?}");
            }
        }
    }
}

/// A PDB of a quarter of a gigabyte: this test itself, built by rustc with every crate it uses.
#[test]
fn large_programs_are_quick() {
    #[inline(never)]
    fn here() -> u32 {
        std::hint::black_box(7)
    }
    here();
    let me = std::env::current_exe().unwrap();
    let t = Instant::now();
    let (_, _, lines) = open(&me);
    println!("open: {:?}, {} files", t.elapsed(), lines.files().len());
    // SAFETY: asks for the module of this program, which stays loaded.
    let base = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) } as u64;
    let rva = (here as fn() -> u32 as usize as u64 - base) as u32;
    let first = Instant::now();
    let at = lines.at(rva).unwrap();
    let first = first.elapsed();
    assert!(at.levels.last().unwrap().function.ends_with("here"), "{at:?}");
    let t = Instant::now();
    for _ in 0..1000 {
        std::hint::black_box(lines.at(rva));
    }
    let again = t.elapsed() / 1000;
    let file = at.levels[at.levels.len() - 1].file;
    let t = Instant::now();
    let coded = lines.coded(file);
    let all = t.elapsed();
    let t = Instant::now();
    assert!(!lines.of(file, coded[0]).is_empty());
    let of = t.elapsed();
    let t = Instant::now();
    lines.variables(rva);
    println!("first line: {first:?}, again: {again:?}, lines of a file: {all:?}, one of them: {of:?}, first variables: {:?}", t.elapsed());
    assert_eq!(lines.problem(), None);
    // Ten times what the design allows, for a computer that is busy with other tests.
    assert!(first < Duration::from_secs(1) && again < Duration::from_millis(1), "{first:?} {again:?}");
    // Changed where a comment does not lead to another build of any part.
    let (Found::Right(text) | Found::Changed(text)) = find(&lines.source(file), &Roots::default()) else { panic!("this file is right here") };
    assert!(text.line(at.levels[at.levels.len() - 1].line).contains("fn here()"), "{}", text.line(at.levels[at.levels.len() - 1].line));
}

#[test]
fn a_screen_of_text_is_quick() {
    let all: String = (0..60_000).map(|i| format!("    static const unsigned int name_{i} = (value->field[{i}] + 0x{i:x}) * \"text\"; /* why */ // x\n")).collect();
    let t = Instant::now();
    let text = Text::new("a.cpp", From::Yours, all);
    println!("{} lines: {:?}", text.count(), t.elapsed());
    let t = Instant::now();
    for l in 0..100 {
        std::hint::black_box((0..60).map(|i| text.inks(l * 500 + i + 1).len()).sum::<usize>());
    }
    let screen = t.elapsed() / 100;
    println!("a screen: {screen:?}");
    assert!(screen < Duration::from_millis(5));
}

/// Damage all over the records of the fixture's functions. Any answer will do, but there has to be one.
#[test]
fn damaged_debug_information_is_survived() {
    for b in ALL.iter().filter(|b| ["fast64", "slow32", "rfast"].contains(&b.what)) {
        let pdb = b.path.with_file_name(debug::wanted(&b.snap, &b.image).unwrap().name);
        let good = fs::read(&pdb).unwrap();
        let find = |what: &[u8]| memchr::memmem::find_iter(&good, what).collect::<Vec<_>>();
        let near: Vec<usize> = ["inlines\0", "variables\0", "source::inlines\0", "source::variables\0"].iter().flat_map(|n| find(n.as_bytes())).collect();
        assert!(!near.is_empty());
        let dir = b.path.parent().unwrap().join("damaged");
        fs::create_dir_all(&dir).unwrap();
        let to = dir.join(pdb.file_name().unwrap());
        let some: Vec<u32> = b.marks.values().flat_map(|&(f, l)| b.lines.of(f, l)).flat_map(|c| c.entries).collect();
        let mut seed = 1u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        let (mut opened, t) = (0, Instant::now());
        for round in 0..80 {
            let mut bad = good.clone();
            for _ in 0..1 + round {
                let at = near[next(near.len())] + next(8192);
                let at = at.saturating_sub(2048).min(bad.len() - 1);
                bad[at] = [0, 0xFF, 0x7F, 0x80, next(256) as u8][next(5)];
            }
            fs::write(&to, &bad).unwrap();
            let Ok(lines) = Lines::open(&to, &b.snap, &b.image, &Token::default()) else { continue };
            opened += 1;
            for &at in &some {
                if let Some(a) = lines.at(at) {
                    (0..a.levels.len()).for_each(|l| drop((lines.statement(at, l, false), lines.statement(at, l, true))));
                    lines.of(a.levels[0].file, a.levels[0].line);
                }
                lines.variables(at);
                if let Some((_, r)) = lines.function(at) {
                    let _ = lines.ready(r.start);
                    lines.slots(b.image.base + r.start as u64);
                }
            }
            lines.definition("Point");
        }
        println!("{}: {opened} of 80 could be opened, {:?}", b.what, t.elapsed());
        assert!(opened > 40);
        // And one that was built again meanwhile.
        fs::write(&to, &good).unwrap();
        let lines = Lines::open(&to, &b.snap, &b.image, &Token::default()).unwrap();
        let other = ALL.iter().find(|o| o.what != b.what).unwrap();
        fs::copy(other.path.with_file_name(debug::wanted(&other.snap, &other.image).unwrap().name), &to).unwrap();
        assert!(lines.at(some[0]).is_none() && lines.problem().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// Every structure that hexed knows of Windows, by the file it is written in.
fn structures() -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for (file, text) in [("nt.h", include_str!("../src/re/types/win32/nt.h")), ("sdk.h", include_str!("../src/re/types/win32/sdk.h")), ("km.h", include_str!("../src/re/types/win32/km.h")), ("msvc.h", include_str!("../src/re/types/win32/msvc.h")), ("file.h", include_str!("../src/re/types/win32/file.h"))] {
        for line in text.lines() {
            let mut words = line.split([' ', '\t']).filter(|w| !w.is_empty() && !w.starts_with("__declspec")).skip_while(|w| *w == "typedef");
            if let (Some("struct" | "union"), Some(name), Some("{")) = (words.next(), words.next(), words.next()) {
                out.push((file, name.trim_start_matches('_').to_string()));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What the place of a field is called there, without the names around it.
fn last(path: &str) -> &str {
    path.rsplit('.').next().unwrap()
}

/// Everything a definition says about its text and its fields, checked against the type itself.
fn check(d: &Definition, types: &Types, name: &str) {
    assert!(d.lines.contains(&d.at.line), "{name}: {:?} {:?}", d.lines, d.at);
    for f in &d.fields {
        let line = d.text.line(f.at.line);
        assert_eq!(&line[f.at.cols.start as usize..f.at.cols.end as usize], last(&f.path), "{name}: {line}");
        assert!(d.lines.contains(&f.at.line), "{name}: {}", f.path);
        assert!(d.under(f.at.line, f.at.cols.start).is_some());
    }
    // Every byte that belongs to a field leads to a text at that place.
    let ty = Type::Named(name.into());
    let size = types.size_of(&ty).min(3000);
    for offset in 0..size {
        let Some(p) = read::place(types, &ty, 0, offset).filter(|p| !p.path.is_empty()) else { continue };
        if p.range.start == 0 && p.range.end == types.size_of(&ty) && size > 8 {
            continue;
        }
        let f = d.field(&p.path, offset as u32).unwrap_or_else(|| panic!("{name}: no text for {} at {offset:x}", p.path));
        let own = f.offset as u64..f.offset as u64 + f.size.max(1) as u64;
        assert!(own.contains(&offset) || p.path.contains('['), "{name}: {} at {offset:x} is shown as {} at {own:x?}", p.path, f.path);
    }
}

#[test]
fn sdk_headers_are_shown_where_they_tell_the_truth() {
    let headers = Headers::here();
    if headers.is_empty() {
        return eprintln!("NOT TESTED: headers, because no Windows SDK is installed");
    }
    for ptr in [8, 4] {
        let types = Types { libs: vec![win32::lib(ptr)] };
        let t = Instant::now();
        let _ = headers.definition(&types, "IMAGE_FILE_HEADER");
        println!("{ptr}: the first one after {:?}", t.elapsed());
        let t = Instant::now();
        let all: Vec<_> = structures().into_iter().filter(|s| types.get(&s.1).is_some()).collect();
        let mut counts: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
        for (file, name) in &all {
            let (what, why) = match headers.definition(&types, name) {
                Ok(d) => {
                    check(&d, &types, name);
                    ("shown", String::new())
                }
                Err(Why::Missing) => ("in no header", name.clone()),
                Err(Why::Differs(e)) => ("not shown", format!("{name}: {e}")),
            };
            counts.entry((file, what)).or_default().push(why);
        }
        println!("{ptr}: {} structures in {:?}", all.len(), t.elapsed());
        for ((file, what), v) in &counts {
            println!("  {file}, {what}: {}", v.len());
            if *what != "shown" {
                println!("    {}", v.join("\n    "));
            }
        }
        let shown = counts.get(&("sdk.h", "shown")).map_or(0, Vec::len);
        assert!(shown > 600, "only {shown}");
        // What public headers shorten is never shown as if it were all.
        for name in ["PEB", "TEB", "LDR_DATA_TABLE_ENTRY", "RTL_USER_PROCESS_PARAMETERS"] {
            assert!(matches!(headers.definition(&types, name), Err(Why::Differs(_))), "{name}");
            let d = definition(&types, name, "", None, &Roots::default(), &headers).unwrap();
            assert_eq!(d.text.from, From::Written);
        }
        let d = definition(&types, "IMAGE_EXPORT_DIRECTORY", "", None, &Roots::default(), &headers).unwrap();
        assert_eq!((d.text.name.as_str(), d.name.as_str()), ("winnt.h", "IMAGE_EXPORT_DIRECTORY"));
        assert_eq!(d.field("NumberOfNames", 24).map(|f| (f.offset, f.size)), Some((24, 4)));
    }
}

#[test]
fn every_structure_can_be_written_out() {
    for ptr in [8, 4] {
        let types = Types { libs: vec![win32::lib(ptr)] };
        for (_, name) in structures().into_iter().filter(|s| types.get(&s.1).is_some()) {
            let d = definition(&types, &name, "", None, &Roots::default(), &Headers::default()).unwrap();
            assert_eq!(d.text.from, From::Written);
            check(&d, &types, &name);
        }
    }
    let types = Types { libs: vec![win32::lib(8)] };
    let d = definition(&types, "RTL_BALANCED_NODE", "", None, &Roots::default(), &Headers::default()).unwrap();
    println!("{}", d.text.all());
    for name in ["IMAGE_SUBSYSTEM", "PVOID", "DWORD"] {
        println!("{}", definition(&types, name, "", None, &Roots::default(), &Headers::default()).unwrap().text.all().lines().take(4).collect::<Vec<_>>().join("\n"));
    }
}

/// The user's own types, and those that a PDB says where to find.
#[test]
fn other_definitions_are_found_where_they_were_written() {
    let source = "#pragma pack(push, 2)\ntypedef struct _Item { char kind; int count; } Item;\n#pragma pack(pop)\nstruct Player {\n    Item items[4]; // what is carried\n#ifdef _WIN64\n    long long health;\n#else\n    int health;\n#endif\n    union { int a, b; struct { short low; short high : 4, rest : 12; } parts; };\n    void (*on_hit)(struct Player *who, int health);\n    Later later;\n};\nstruct Later { int x; };\n";
    for ptr in [8, 4] {
        let known = Types { libs: vec![win32::lib(ptr)] };
        let own = parse::c("Yours", source, ptr, &known).unwrap();
        let types = Types { libs: vec![Arc::new(own), win32::lib(ptr)] };
        let d = definition(&types, "Player", source, None, &Roots::default(), &Headers::default()).unwrap();
        assert_eq!((d.text.from.clone(), d.lines.clone(), d.at.line), (From::Yours, 4..15, 4));
        check(&d, &types, "Player");
        let places: Vec<(&str, u32, u32)> = d.fields.iter().map(|f| (f.path.as_str(), f.at.line, f.offset)).collect();
        let at = |n: &str| places.iter().find(|p| p.0 == n).copied().unwrap_or_else(|| panic!("{n}: {places:?}"));
        assert_eq!(at("items"), ("items", 5, 0));
        assert_eq!(at("health").1, if ptr == 8 { 7 } else { 9 });
        assert_eq!(d.idle.iter().map(|s| s.line).collect::<Vec<_>>(), [if ptr == 8 { 9 } else { 7 }]);
        assert_eq!(at("b").2, at("a").2);
        assert_eq!((at("parts.high").2, d.fields.iter().find(|f| f.path == "parts.rest").unwrap().bits), (at("a").2 + 2, Some((4, 12))));
        assert_eq!(at("on_hit").1, 12);
        assert!(!places.iter().any(|p| p.0 == "who" || p.0 == "count"), "{places:?}");
        // On what lies in an item the text of the player shows the items.
        assert_eq!(d.field("items[2].count", 14).unwrap().path, "items");
        let item = definition(&types, "_Item", source, None, &Roots::default(), &Headers::default()).unwrap();
        assert_eq!((item.name.as_str(), item.field("count", 2).unwrap().offset), ("Item", 2));
    }
    for b in ALL.iter().filter(|b| !b.rust) {
        let types = Types { libs: b.types.libs.iter().cloned().chain([win32::lib(if b.bits == 64 { 8 } else { 4 })]).collect() };
        for name in ["Point", "Owner"] {
            let d = definition(&types, name, "", Some(&b.lines), &Roots::default(), &Headers::default()).unwrap();
            assert!(matches!(&d.text.from, From::File { path, changed: false } if path.starts_with(fixtures())), "{name} in {}: {:?}", b.what, d.text.from);
            check(&d, &types, name);
            assert_eq!(d.fields.len(), if name == "Point" { 4 } else { 2 }, "{:?}", d.fields);
            assert!(d.text.line(d.at.line).contains(name));
        }
    }
}

/// A source line gives the name under the pointer, the variables give its value.
#[test]
fn files_of_a_pdb_are_found_and_checked() {
    for b in ALL.iter() {
        let (file, line) = b.mark("loops_square");
        let source = b.lines.source(file);
        assert_eq!(source.checksums.len(), 1, "{}", b.what);
        let Found::Right(text) = find(&source, &Roots::default()) else { panic!("{}: {} is not right", b.what, source.path) };
        let col = text.line(line).find("square").unwrap() as u32;
        assert_eq!(text.name(line, col).unwrap().1, "square");
        // Elsewhere, and changed.
        let dir = b.path.parent().unwrap().join("moved");
        fs::create_dir_all(dir.join("fixtures")).unwrap();
        // A project of its own, since the right file is in this one.
        fs::create_dir_all(dir.join(".git")).unwrap();
        let name = Path::new(&source.path).file_name().unwrap().to_owned();
        let bytes = fs::read(fixtures().join(&name)).unwrap();
        let other = hexed::re::source::SourceFile { path: format!(r"Q:\gone\fixtures\{}", name.to_str().unwrap()), ..source.clone() };
        assert!(matches!(find(&other, &Roots::default()), Found::Missing | Found::Refused));
        let mut roots = Roots { beside: vec![dir.join("bin")], ..Default::default() };
        fs::write(dir.join("fixtures").join(&name), &bytes).unwrap();
        assert!(matches!(find(&other, &roots), Found::Right(_)));
        fs::write(dir.join("fixtures").join(&name), [&bytes[..], b"\n"].concat()).unwrap();
        assert!(matches!(find(&other, &roots), Found::Changed(_)));
        roots.beside.clear();
        roots.learn(&other.path, &fixtures().join(&name));
        assert!(matches!(find(&other, &roots), Found::Right(_)));
    }
}

/// The file that the user picks is opened wherever it lies, and nothing else is on its account.
#[test]
fn a_picked_file_speaks_for_itself_alone() {
    let named = |name: &str| hexed::re::source::SourceFile { path: format!(r"Q:\gone\{name}"), checksums: vec![] };
    // `\\?\` is refused in paths that a PDB makes up, as shares are.
    let spelled = |name: &str| PathBuf::from(format!(r"\\?\{}", fixtures().join(name).display()).replace('/', "\\"));
    let mut roots = Roots::default();
    roots.learn(&named("source_ui.cpp").path, &spelled("source_ui.cpp"));
    assert!(matches!(find(&named("source_ui.cpp"), &roots), Found::Right(_)));
    assert!(spelled("source_other.cpp").exists());
    assert!(!matches!(find(&named("source_other.cpp"), &roots), Found::Right(_) | Found::Changed(_)));
    // Why it cannot be shown is said, and an answer that is given later counts.
    roots.learn(&named("source_ui.cpp").path, &spelled("nobody.cpp"));
    assert!(!matches!(find(&named("source_ui.cpp"), &roots), Found::Right(_)));
    roots.learn(&named("source_ui.cpp").path, &fixtures().join("source_ui.cpp"));
    assert!(matches!(find(&named("source_ui.cpp"), &roots), Found::Right(_)));
}
