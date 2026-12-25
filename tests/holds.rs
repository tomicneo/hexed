//! What containers hold, read out of programs that stand still, and questions in the words of these
//! programs: see `re::source::{holds, say}`.
#![cfg(windows)]
mod common;

use common::{Fixture, Run, hit, launch};
use hexed::{
    core::{buffer::Snapshot, jobs::Token},
    dbg::{Breakpoint, Place, View},
    re::{
        image,
        source::{FileId, Lines, Variable, holds::{Holds, Thing}, say::Say},
        sym::{Options, debug},
        types::{Types, read},
    },
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock},
};

struct Built {
    what: &'static str,
    path: PathBuf,
    lines: Lines,
    types: Types,
    file: FileId,
    text: Vec<String>,
}

/// Name, bits, and what is given to the compiler.
const KINDS: [(&str, u32, &[&str]); 6] = [
    ("slow64", 64, &["/Od"]),
    ("fast64", 64, &["/O2"]),
    ("slow32", 32, &["/Od"]),
    ("fast32", 32, &["/O2"]),
    ("rslow", 64, &["-Copt-level=0"]),
    ("rfast", 64, &["-Copt-level=3"]),
];

fn build((what, bits, flags): (&'static str, u32, &'static [&'static str])) -> Option<Built> {
    let rust = what.starts_with('r');
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(if rust { "holds.rs" } else { "holds.cpp" });
    let text = fs::read_to_string(&source).unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("holds-{:08x}-{what}", crc32fast::hash(text.as_bytes())));
    let _turn = (!dir.exists()).then(common::turn);
    if !dir.exists() {
        // Built elsewhere and moved into place, so that half a program is never looked at.
        let work = dir.with_extension(std::process::id().to_string());
        fs::create_dir_all(&work).unwrap();
        let mut c;
        if rust {
            c = Command::new("rustc");
            c.args(["-g", "--edition", "2024", "-o", &format!("{what}.exe")]).args(flags).arg(&source);
        } else {
            let target = if bits == 64 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" };
            let Some(cl) = cc::windows_registry::find(target, "cl.exe") else {
                eprintln!("NOT TESTED: {what}, because there is no compiler for it");
                return None;
            };
            c = cl;
            c.args(["/nologo", "/EHsc", "/MT", "/std:c++17", "/utf-8", "/Zi", &format!("/Fe:{what}.exe")]).args(flags).arg(&source).args(["/link", "/INCREMENTAL:NO"]);
        }
        let out = c.current_dir(&work).output().unwrap();
        assert!(out.status.success(), "{what}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        common::into_place(&work, &dir);
    }
    let path = dir.join(format!("{what}.exe"));
    let data = fs::read(&path).unwrap();
    let image = Arc::new(image::parse(&data).unwrap());
    let snap = Snapshot::from_vec(data);
    let pdb = path.with_file_name(debug::wanted(&snap, &image).unwrap().name);
    let lines = Lines::open(&pdb, &snap, &image, &Token::default()).unwrap();
    let loaded = debug::load(&snap, &image, Some(&path), &Options::default(), &Token::default());
    let types = Types { libs: vec![loaded.types.unwrap()] };
    let file = lines.file(source.to_str().unwrap()).unwrap();
    Some(Built { what, path, lines, types, file, text: text.lines().map(Into::into).collect() })
}

static ALL: LazyLock<Vec<Built>> = LazyLock::new(|| KINDS.into_iter().filter_map(build).collect());

/// A program at the line marked `@stop`, with what its variables hold there.
struct Stopped {
    run: Run,
    view: Arc<View>,
    base: u64,
    rva: u32,
}

impl Built {
    fn stop(&self) -> Stopped {
        let line = self.text.iter().position(|l| l.contains("// @stop")).unwrap() as u32 + 1;
        let rva = self.lines.of(self.file, line)[0].entries[0];
        let f = Fixture { path: self.path.clone(), name: format!("{}.exe", self.what), exports: HashMap::new() };
        let run = Run::start(launch(&f, ""), vec![Breakpoint::at(Place::Module(f.name.clone(), rva as u64))]);
        let view = run.first();
        assert!(hit(&view).is_some(), "{}: {:?}", self.what, view.status);
        let base = view.ip().unwrap() - rva as u64;
        Stopped { run, view, base, rva }
    }
}

impl Stopped {
    fn read(&self, va: u64, out: &mut [u8]) -> bool {
        self.run.session.memory().read(va, out) == out.len()
    }
    fn register(&self, n: &str) -> Option<u128> {
        self.view.registers.iter().find(|r| r.name == n).map(|r| r.value)
    }
    /// What a variable holds, if the compiler kept it.
    fn thing(&self, v: &Variable) -> Option<Thing> {
        if v.lost || v.parts.is_empty() || v.parts.iter().any(|p| p.maybe) {
            return None;
        }
        let (register, memory) = (|n: &str| self.register(n), |va, out: &mut [u8]| self.read(va, out));
        Some(Thing { ty: v.ty.clone(), bytes: v.bytes(self.base, register, memory), at: v.address(self.base, register, memory), bits: None })
    }
}

#[test]
fn everything_reads_as_the_source_says() {
    for b in ALL.iter() {
        let s = b.stop();
        let read = |va: u64, out: &mut [u8]| s.read(va, out);
        let h = Holds { types: &b.types, read: &read };
        let all = b.lines.variables(s.rva);
        let (mut right, mut wrong, mut gone) = (0, vec![], vec![]);
        for l in &b.text {
            let Some((code, want)) = l.split_once("//= ") else { continue };
            let head = code.split(['=', ';', '{', '(']).next().unwrap().split('[').next().unwrap();
            let name = if b.what.starts_with('r') { code.split_whitespace().nth(if code.contains("let mut") { 2 } else { 1 }).unwrap().trim_end_matches(':') } else { head.split_whitespace().last().unwrap().trim_start_matches('*') };
            let Some(v) = all.iter().find(|v| v.name == name) else { gone.push(name); continue };
            // Of some the compiler keeps a part, and then only that is shown.
            let Some(t) = s.thing(v).filter(|t| !b.what.contains("fast") || t.bytes.iter().all(Option::is_some)) else { gone.push(name); continue };
            let mut parts = want.split(" | ");
            let (line, rows) = (parts.next().unwrap(), parts.collect::<Vec<_>>());
            let has = h.line(&t).unwrap_or("nothing".into());
            // Addresses are different each time.
            if has != line && !line.strip_suffix('*').is_some_and(|l| has.starts_with(l)) {
                wrong.push(format!("{name}: {} is {has}, not {line}", read::name(&v.ty)));
                continue;
            }
            let held = h.rows(&t, 0, 100);
            let mut has: Vec<String> = held.list.iter().map(|r| format!("{} {}", r.name, h.line(&r.thing).unwrap_or("nothing".into()))).collect();
            // The order in which things are hashed is nobody's business.
            has.truncate(rows.len().max(if rows.is_empty() { 0 } else { has.len() }));
            if has.iter().zip(&rows).any(|(a, b)| a != b) || has.len() < rows.len() {
                wrong.push(format!("{name}: {has:?}, not {rows:?}"));
                continue;
            }
            right += 1;
        }
        assert!(wrong.is_empty(), "{}:\n{}", b.what, wrong.join("\n"));
        eprintln!("{}: {right} are right, not kept: {gone:?}", b.what);
        assert!(gone.is_empty() || b.what.contains("fast"), "{}: {gone:?}", b.what);
        assert!(right > 20, "{}: only {right}", b.what);
        assert_eq!(s.run.finish(), 0, "{} goes on as if nobody had looked", b.what);
    }
}

const CPP: [(&str, bool); 38] = [
    ("count == -5", true),
    ("count > 0", false),
    ("byte > 100 && byte < 201", true),
    ("huge > 5", true),
    ("huge < 0", false),
    ("yes && !nothing", true),
    ("letter == 'x'", true),
    ("mood == Angry", true),
    ("mood == Mood::Calm", false),
    ("nothing == null", true),
    ("*leads == count", true),
    ("words == \"plain words\"", true),
    ("words == \"plain\"", false),
    ("letters == \"abc\"", true),
    ("letters[1] == 'b'", true),
    ("numbers[1] + numbers[2] == 5", true),
    ("bits.high == -3 && bits.low == 5", true),
    ("brief == \"short\"", true),
    ("brief == \"shorty\"", false),
    ("longer == \"a text that is too long to be kept inside of the string\"", true),
    ("longer == \"a text\"", false),
    ("empty.empty()", true),
    ("empty == \"\"", true),
    ("view == \"text\"", true),
    ("wstring != \"wide\"", true),
    ("three.size() == 3", true),
    ("three[1] == -8", true),
    ("players[1].health < 0", true),
    ("players[0].health < players[1].health", false),
    ("players[0].name == \"Ada\"", true),
    ("hero.health > 5", true),
    ("hero.mood == Angry", false),
    ("kills.size() == 3 && sorted.size() == 4 && names.size() == 1", true),
    ("owned->health == -1", true),
    ("owned && !gone", true),
    ("*shared == 77", true),
    ("ring->next->number == 2", true),
    ("ring.next.next.number / -1 == -1", true),
];

const RUST: [(&str, bool); 26] = [
    ("count == -5", true),
    ("huge > 5", true),
    ("yes", true),
    ("mood == Mood::Angry", true),
    ("calm == Angry", false),
    ("text == \"a text\"", true),
    ("text == \"a\"", false),
    ("owned == \"owned\"", true),
    ("empty.is_empty()", true),
    ("numbers.len() == 3", true),
    ("numbers[1] == -8", true),
    ("people[1].health < 0", true),
    ("people[1].name == \"Bob\"", true),
    ("people[0].name == \"Bob\"", false),
    ("hero.name == \"Ada\"", true),
    ("slice[0] == -8 && slice.len() == 2", true),
    ("array[2] == 3", true),
    ("boxed.health == 90", true),
    ("*shared == 77", true),
    ("*across == \"arc\"", true),
    ("kills.len() == 1", true),
    ("seen.len() == 1", true),
    ("letter == 'é'", true),
    ("letters[1] == 'ß'", true),
    ("tuple.0 == 1", true),
    ("tuple.1 == \"b\"", true),
];

/// What is typed in the program's words is answered by the window and by the engine, and both say the same.
#[test]
fn the_window_and_the_engine_agree() {
    for b in ALL.iter() {
        let s = b.stop();
        let read = |va: u64, out: &mut [u8]| s.read(va, out);
        let h = Holds { types: &b.types, read: &read };
        let all = b.lines.variables(s.rva);
        let find = |n: &str| all.iter().find(|v| v.name == n);
        let optimised = b.what.contains("fast");
        let questions: &[(&str, bool)] = if b.what.starts_with('r') { &RUST } else { &CPP };
        let (mut later, mut wrong) = (vec![], vec![]);
        for (text, want) in questions {
            let say = Say::parse(text).unwrap();
            let now = say.value(h, &|n| Ok(find(n).and_then(|v| s.thing(v)))).and_then(|v| v.truth(&h));
            let name = format!("{}.exe", b.what);
            let asked = say.asked(h, &|n| find(n).map(|v| Ok((v.ty.clone(), v.spot(&name)?))).transpose().map_err(|e: &str| e.to_string()));
            match (&now, &asked) {
                (Ok(v), Ok(q)) if v == want => later.push(if *want { format!("({q})") } else { format!("!({q})") }),
                // The compiler has moved it, or thrown it away.
                (Err(_), _) | (Ok(true | false), Err(_)) if optimised && now.as_ref().is_ok_and(|v| v == want) | now.is_err() => {}
                _ => wrong.push(format!("{text}: {now:?}, {asked:?}")),
            }
        }
        assert!(wrong.is_empty(), "{}:\n{}", b.what, wrong.join("\n"));
        assert_eq!(s.run.finish(), 0);
        eprintln!("{}: {} of {} are asked by the engine", b.what, later.len(), questions.len());
        // The engine stops at the line only if all of them are as they should be.
        for some in later.chunks(4) {
            let condition = some.join(" && ");
            let f = Fixture { path: b.path.clone(), name: format!("{}.exe", b.what), exports: HashMap::new() };
            let run = Run::start(launch(&f, ""), vec![Breakpoint { condition: condition.clone(), ..Breakpoint::at(Place::Module(f.name.clone(), s.rva as u64)) }]);
            let v = run.first();
            assert!(v.breakpoints[0].error.is_empty() && hit(&v).is_some(), "{}: {condition}: {:?} {}", b.what, v.status, v.breakpoints[0].error);
            assert_eq!(run.finish(), 0);
        }
    }
}
