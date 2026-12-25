//! Programs that print what their variables hold, against what `Lines` finds on the way there, for
//! every kind of build: a breakpoint on each line that prints has to be met as often as it prints.
use super::*;
use common::launch;
use hexed::re::source::Code;
use std::sync::OnceLock;

struct Says {
    what: &'static str,
    bits: u32,
    path: PathBuf,
    image: Arc<Image>,
    snap: Snapshot,
    lines: Lines,
    types: Types,
}

/// Name, bits, and what is given to the compiler, behind `/link` to the linker.
const KINDS: [(&str, u32, &[&str]); 11] = [
    ("od64", 64, &["cl", "/Od", "/Zi", "/link", "/INCREMENTAL:NO"]),
    ("od32", 32, &["cl", "/Od", "/Zi", "/link", "/INCREMENTAL:NO"]),
    // As Visual Studio builds a program that is to be debugged.
    ("vs64", 64, &["cl", "/Od", "/ZI", "/RTC1", "/JMC", "/link", "/INCREMENTAL"]),
    ("vs32", 32, &["cl", "/Od", "/ZI", "/RTC1", "/JMC", "/link", "/INCREMENTAL"]),
    ("o264", 64, &["cl", "/O2", "/Zi", "/link", "/INCREMENTAL:NO", "/OPT:REF", "/OPT:ICF"]),
    ("o232", 32, &["cl", "/O2", "/Zi", "/link", "/INCREMENTAL:NO", "/OPT:REF", "/OPT:ICF"]),
    ("ltcg32", 32, &["cl", "/O2", "/GL", "/Gy", "/Zi", "/link", "/LTCG", "/INCREMENTAL:NO", "/OPT:REF", "/OPT:ICF"]),
    ("clang64", 64, &["clang-cl", "/O2", "/Zi", "/link", "/INCREMENTAL:NO"]),
    ("clang32", 32, &["clang-cl", "/O2", "/Zi", "/link", "/INCREMENTAL:NO"]),
    ("rslow", 64, &["rustc", "-Copt-level=0"]),
    ("rfast", 64, &["rustc", "-Copt-level=3"]),
];

/// A build, made when it is first wanted.
fn says(what: &str) -> Option<&'static Says> {
    static ALL: [OnceLock<Option<Says>>; KINDS.len()] = [const { OnceLock::new() }; KINDS.len()];
    let i = KINDS.iter().position(|k| k.0 == what).unwrap();
    let (what, bits, flags) = KINDS[i];
    let new = || {
        let sources: &[&str] = if flags[0] == "rustc" { &["source_says.rs"] } else { &["source_says.cpp", "source_says_a.cpp", "source_says_b.cpp", "source_says.h"] };
        let path = made(what, sources, || {
            let files = sources.iter().filter(|s| !s.ends_with(".h")).map(|s| fixtures().join(s));
            let mut c;
            if flags[0] == "rustc" {
                c = Command::new("rustc");
                c.args(["-g", "--edition", "2024", "-o", &format!("{what}.exe")]).args(&flags[1..]).args(files);
                return Some(c);
            }
            c = cl(bits)?;
            if flags[0] == "clang-cl" {
                Command::new("clang-cl").arg("--version").output().ok()?;
                let mut clang = Command::new("clang-cl");
                // With the folders of the headers and libraries.
                clang.envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))).args(["/nologo", if bits == 64 { "-m64" } else { "-m32" }, "/D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH"]);
                c = clang;
            }
            let link = flags.iter().position(|f| *f == "/link").unwrap();
            c.args(["/EHsc", "/MT", "/std:c++20", "/D_CRT_SECURE_NO_WARNINGS", &format!("/Fe:{what}.exe")]).args(&flags[1..link]).args(files).args(&flags[link..]);
            Some(c)
        });
        let Some(path) = path else {
            eprintln!("NOT TESTED: {what}, because there is no compiler for it");
            return None;
        };
        let (image, snap, lines) = open(&path);
        let loaded = debug::load(&snap, &image, Some(&path), &Options::default(), &Token::default());
        Some(Says { what, bits, path, image, snap, lines, types: Types { libs: vec![loaded.types.expect("types")] } })
    };
    ALL[i].get_or_init(new).as_ref()
}

/// What the program printed on a line: names, and their values as a letter for the kind and a number.
struct Said {
    file: String,
    line: u32,
    names: Vec<String>,
    values: Vec<(char, i64)>,
}

fn said(path: &Path) -> Vec<Said> {
    let line = |l: &str| {
        let p: Vec<&str> = l.split('|').collect();
        let values = p[3].split(',').filter(|v| !v.is_empty()).map(|v| (v.chars().next().unwrap(), v[1..].parse().unwrap())).collect();
        Said { file: p[0].into(), line: p[1].parse().unwrap(), names: p[2].split(", ").map(Into::into).collect(), values }
    };
    String::from_utf8_lossy(&fs::read(path).unwrap()).lines().map(line).collect()
}

/// Registers by name, as they are in a view.
fn register(v: &View) -> impl Fn(&str) -> Option<u128> {
    |n| v.registers.iter().find(|r| r.name == n).map(|r| r.value)
}

impl Says {
    fn fixture(&self) -> Fixture {
        Fixture { path: self.path.clone(), name: format!("{}.exe", self.what), exports: HashMap::new() }
    }

    /// Run it with breakpoints. It prints into a file of its own for each test.
    fn run(&self, test: &str, points: &[u32]) -> (Run, PathBuf) {
        let f = self.fixture();
        let out = self.path.with_file_name(format!("{test}-{}.txt", std::process::id()));
        let points = points.iter().map(|&p| Breakpoint::at(Place::Module(f.name.clone(), p as u64))).collect();
        (Run::start(launch(&f, out.to_str().unwrap()), points), out)
    }

    /// A file as the program names itself.
    fn file(&self, path: &str) -> FileId {
        let full = if path.contains(':') { path.to_string() } else { format!(r"\{path}") };
        let full = full.replace('/', "\\").to_lowercase();
        self.lines.files().iter().position(|f| f.replace('/', "\\").to_lowercase().ends_with(&full)).unwrap_or_else(|| panic!("{path} is not in {}", self.what)) as FileId
    }

    fn main_file(&self) -> FileId {
        self.file(if self.what.starts_with('r') { "source_says.rs" } else { "source_says.cpp" })
    }

    /// The line with this text, and all code of it.
    fn line(&self, text: &str) -> (u32, Vec<Code>) {
        let all = fs::read_to_string(fixtures().join(if self.what.starts_with('r') { "source_says.rs" } else { "source_says.cpp" })).unwrap();
        let line = all.lines().position(|l| l.contains(text)).unwrap_or_else(|| panic!("no line with {text}")) as u32 + 1;
        (line, self.lines.of(self.main_file(), line))
    }

    /// Whether a value in a stopped program is what the program printed, or why it is not known.
    fn is(&self, r: &Run, v: &View, rva: u32, level: usize, name: &str, printed: (char, i64)) -> Result<bool, &'static str> {
        let base = v.modules[0].base;
        let (var, path) = self.lines.meant(&self.types, rva, level, name).ok_or("not there")?;
        if var.lost {
            return Err("lost");
        }
        if var.parts.iter().any(|p| p.maybe) {
            return Err("not sure");
        }
        let read = |at, out: &mut [u8]| r.session.memory().read(at, out) == out.len();
        let whole = |b: &[Option<u8>]| b.iter().copied().collect::<Option<Vec<u8>>>().filter(|b| !b.is_empty()).ok_or("not kept");
        let value = (var.ty.clone(), var.bytes(base, register(v), read));
        whole(&value.1)?;
        let (mut ty, bytes) = inside(&self.types, value, &path, &read).ok_or("not kept")?;
        let mut bytes = whole(&bytes)?;
        // A reference to what was printed.
        while let Type::Pointer(to) = self.types.strip(&ty).clone()
            && printed.0 != 'p'
        {
            let at = bytes.iter().rev().fold(0, |a, b| a << 8 | *b as u64);
            bytes = vec![0; self.types.size_of(&to) as usize];
            assert!(read(at, &mut bytes), "{name} leads to {at:x}");
            ty = *to;
        }
        if matches!(self.types.strip(&ty), Type::Prim(Prim::Float(4))) {
            bytes = (f32::from_le_bytes(bytes.try_into().unwrap()) as f64).to_le_bytes().to_vec();
        }
        Ok(bytes.len() <= 8 && printed.1.to_le_bytes()[..bytes.len()] == bytes)
    }
}

/// Stops wherever a line prints, and compares. `met` can differ on lines with one of the texts in
/// `uneven`, `right` values are at least found, and at most one of `most` is wrong.
fn check(what: &str, uneven: &[&str], right: usize, most: usize) {
    let Some(b) = says(what) else { return };
    let printed = b.path.with_file_name(format!("alone-{}.txt", std::process::id()));
    assert_eq!(Command::new(&b.path).arg(&printed).status().unwrap().code(), Some(77));
    let all = said(&printed);
    let mut places: BTreeMap<(FileId, u32), (Vec<Code>, Vec<&Said>)> = BTreeMap::new();
    for s in &all {
        let file = b.file(&s.file);
        places.entry((file, s.line)).or_insert_with(|| (b.lines.of(file, s.line), vec![])).1.push(s);
    }
    let mut points: Vec<u32> = places.values().flat_map(|p| &p.0).flat_map(|c| c.entries.clone()).collect();
    points.sort_unstable();
    points.dedup();
    let (r, out) = b.run("stops", &points);
    let mut v = r.first();
    let mut met: BTreeMap<(FileId, u32), usize> = BTreeMap::new();
    let (mut ok, mut wrong, mut unknown) = (0, vec![], BTreeMap::<&str, BTreeSet<String>>::new());
    // Whether it came to a breakpoint while it was leaving a line.
    let mut there = false;
    while v.alive() {
        if hit(&v).is_none() && !std::mem::take(&mut there) {
            // The program raises some errors itself.
            v = r.next(Do::ContinueWithException);
            continue;
        }
        let rva = |v: &View| v.ip().unwrap().wrapping_sub(v.modules[0].base) as u32;
        let at = rva(&v);
        let levels = b.lines.at(at).unwrap_or_else(|| panic!("{what}: no line at {at:x}")).levels;
        let mut stay = vec![];
        for (&(file, line), (codes, said)) in places.iter().filter(|p| p.1.0.iter().any(|c| c.entries.contains(&at))) {
            let level = levels.iter().position(|l| (l.file, l.line) == (file, line)).unwrap_or_else(|| panic!("{what}: line {line} is not at {at:x}: {levels:?}"));
            let times = met.entry((file, line)).or_default();
            if let Some(s) = said.get(*times) {
                for (name, value) in s.names.iter().zip(&s.values).filter(|v| v.1.0 != 'p') {
                    match b.is(&r, &v, at, level, name, *value) {
                        Ok(true) => ok += 1,
                        Ok(false) => wrong.push(format!("{}:{line} {name} at {at:x}, round {times}, is not {value:?}", s.file)),
                        Err(why) => drop(unknown.entry(why).or_default().insert(format!("{line} {name}"))),
                    }
                }
            }
            *times += 1;
            stay.extend(codes.iter().filter(|c| c.entries.contains(&at)).flat_map(|c| c.rest(at)));
        }
        // On from here as `Code::rest` says.
        let function = b.lines.function(at);
        for step in 0.. {
            let now = v.ip().map_or(0, |_| rva(&v));
            if stay.is_empty() || !v.alive() || step > 0 && !stay.iter().any(|r| r.contains(&now)) || b.lines.function(now) != function {
                there = step > 0 && points.contains(&now);
                break;
            }
            assert!(step < 5000, "{what}: never leaves the line at {at:x}");
            v = over(b.bits, &r, &v);
        }
        if !there {
            v = r.next(Do::Continue);
        }
    }
    assert_eq!(r.end(), 77, "{what}");
    fs::remove_file(printed).unwrap();
    let _ = fs::remove_file(out);
    println!("{what}: {ok} right, {} wrong {wrong:#?}, others {unknown:?}", wrong.len());
    for (&(file, line), (codes, said)) in &places {
        let times = met.get(&(file, line)).copied().unwrap_or(0);
        let text = fs::read_to_string(&said[0].file).ok().and_then(|t| Some(t.lines().nth(line as usize - 1)?.trim().to_string())).unwrap_or_default();
        if times != said.len() {
            println!("{what}: line {line}, {text}, printed {} times and was met {times} times", said.len());
        }
        assert!(times == said.len() || uneven.iter().any(|u| text.contains(u)), "{what}: line {line}, {text}, printed {} times and was met {times} times: {codes:x?}", said.len());
    }
    assert!(ok >= right && wrong.len() <= most, "{what}: {ok} right, {} wrong", wrong.len());
    if most == 0 && right > 100 {
        assert!(unknown.is_empty(), "{what}: {unknown:?}");
    }
    // A stack that the function aligns itself.
    assert!(!wrong.iter().any(|w| w.contains("local") || w.contains("w.")), "{what}: {wrong:#?}");
}

/// The body of a coroutine is one line for two pieces of code that both run at its start.
const RESUMED: &str = "LOOK(i, steps);";

#[test]
fn unoptimised_programs_have_every_value() {
    check("od64", &[RESUMED], 250, 0);
    check("od32", &[RESUMED], 250, 0);
}
#[test]
fn programs_from_visual_studio_have_every_value() {
    check("vs64", &[RESUMED], 250, 0);
    check("vs32", &[RESUMED], 250, 0);
}
/// Where the compiler moves code about, its PDB calls some values by a name too early or too late.
#[test]
fn optimised_programs_are_met_as_often_as_they_run() {
    check("o264", &[RESUMED], 145, 25);
    check("o232", &[RESUMED], 140, 40);
    check("ltcg32", &[RESUMED], 110, 40);
}
#[test]
fn programs_from_clang_are_met_as_often_as_they_run() {
    check("clang64", &[], 130, 5);
    // The first copy of the lambda has its sums worked out ahead and is too unlike the others, and code
    // that several cases share counts as a line of one of them.
    check("clang32", &["LOOK(step, next, base, wide, total);", "LOOK(own, r);"], 140, 10);
}
#[test]
fn rust_programs_are_met_as_often_as_they_run() {
    check("rslow", &[], 54, 0);
    check("rfast", &["out, w, h"], 20, 3);
}

/// Variables of a function that waits for a call to come back: asked one byte before the return address,
/// with only those registers that a called function gives back.
#[test]
fn callers_have_their_variables() {
    for (what, right, sure) in [("od64", 200, true), ("vs64", 200, true), ("od32", 200, true), ("vs32", 200, true), ("o264", 95, false)] {
        let Some(b) = says(what) else { continue };
        let ptr = b.bits as u64 / 8;
        let start = b.lines.function(b.line("void look_(").1[0].entries[0]).unwrap().1.start;
        let (r, out) = b.run("callers", &[start]);
        let mut v = r.first();
        let mut calls = vec![];
        while v.alive() {
            if hit(&v).is_none() {
                v = r.next(Do::ContinueWithException);
                continue;
            }
            let base = v.modules[0].base;
            let sp = register(&v)(if ptr == 8 { "rsp" } else { "esp" }).unwrap() as u64;
            let mut back = [0; 8];
            assert!(r.session.memory().read(sp, &mut back[..ptr as usize]) == ptr as usize);
            let call = (u64::from_le_bytes(back) - base) as u32 - 1;
            let known = |n: &str| match n {
                "rsp" | "esp" => Some(sp as u128 + ptr as u128),
                "rbx" | "rbp" | "rsi" | "rdi" | "r12" | "r13" | "r14" | "r15" | "ebx" | "ebp" | "esi" | "edi" => register(&v)(n),
                _ => None,
            };
            let read = |at, out: &mut [u8]| r.session.memory().read(at, out) == out.len();
            let vars: Vec<_> = b.lines.variables(call).into_iter().map(|x| (x.bytes(base, known, read), x)).collect();
            calls.push((b.lines.at(call).unwrap_or_else(|| panic!("{what}: no line at the call {call:x}")), vars));
            v = r.next(Do::Continue);
        }
        r.end();
        let all = said(&out);
        fs::remove_file(out).unwrap();
        assert_eq!(all.len(), calls.len());
        let (mut ok, mut lost, mut wrong) = (0, 0, vec![]);
        for (s, (at, vars)) in all.iter().zip(&calls) {
            let Some(level) = at.levels.iter().position(|l| l.line == s.line) else {
                assert!(!sure, "{what}: the call of line {} is at {:?}", s.line, at.levels);
                continue;
            };
            for (name, value) in s.names.iter().zip(&s.values).filter(|v| v.1.0 != 'p') {
                let Some((bytes, var)) = vars.iter().find(|x| x.1.name == *name && x.1.level == level) else { continue };
                lost += var.lost as usize;
                // References and floats are printed as something else.
                if matches!(b.types.strip(&var.ty), Type::Pointer(_) | Type::Prim(Prim::Float(4))) || var.parts.iter().any(|p| p.maybe) {
                    continue;
                }
                let Some(bytes) = bytes.iter().copied().collect::<Option<Vec<u8>>>().filter(|b| !b.is_empty()) else { continue };
                if value.1.to_le_bytes()[..bytes.len()] == bytes { ok += 1 } else { wrong.push(format!("{}: {name} is {bytes:x?} and not {value:?}", s.line)) }
            }
        }
        println!("{what}: {ok} right, {lost} lost, wrong {wrong:?}");
        assert!(ok >= right && lost == 0 && wrong.is_empty(), "{what}: {ok} right, {lost} lost, wrong {wrong:#?}");
    }
}

/// A breakpoint on the line that a function begins with, and a step into it, stop where its arguments
/// are in place; and a call leads there also through the jumps of a program that is linked bit by bit.
#[test]
fn functions_open_with_their_arguments() {
    for what in ["od64", "od32", "vs64", "vs32"] {
        let Some(b) = says(what) else { continue };
        let file = b.main_file();
        let all: Vec<Code> = b.lines.coded(file).into_iter().flat_map(|l| b.lines.of(file, l)).filter(|c| !c.inlined).collect();
        let (mut opened, mut arguments, mut calls) = (0, 0, 0);
        let mut functions: Vec<Range<u32>> = all.iter().filter_map(|c| b.lines.function(c.ranges[0].start)).map(|f| f.1).collect();
        functions.sort_by_key(|f| f.start);
        functions.dedup();
        for f in &functions {
            let ready = b.lines.ready(f.start).unwrap_or_else(|| panic!("{what}: {f:x?} is never ready"));
            assert!(b.lines.at(ready).is_some(), "{what}: no line at {ready:x}");
            let placed = |at| b.lines.variables(at).into_iter().filter(|v| v.arg && !v.parts.is_empty()).map(|v| v.name).collect::<Vec<_>>();
            for c in all.iter().filter(|c| c.ranges[0].start == f.start) {
                assert!(c.entries.iter().all(|&e| placed(e) == placed(ready)), "{what}: {} at {:x?} and {ready:x}", c.function, c.entries);
                opened += 1;
                arguments += placed(ready).len();
            }
            let mut code = vec![0; f.len()];
            evidence::bytes(&b.image, &b.snap, b.image.base + f.start as u64, &mut code);
            for i in Decoder::with_ip(b.bits, &code, f.start as u64, 0).into_iter().filter(|i| i.is_call_near()) {
                let to = i.near_branch_target() as u32;
                if b.lines.function(to).is_none() {
                    // To a function with source, if to any.
                    if let Some(at) = b.lines.ready(to) {
                        assert!(b.lines.at(at).is_some());
                        calls += 1;
                    }
                }
            }
        }
        println!("{what}: {} functions, {opened} opening lines with {arguments} arguments, {calls} calls through jumps", functions.len());
        assert!(opened >= 30 && arguments >= 50 && (what.starts_with("od") || calls > 50));
    }
}

/// `let v = v + 1;` makes another variable. The last one is meant, and it hides the others.
#[test]
fn the_last_of_several_names_counts() {
    let Some(b) = says("rslow") else { return };
    let at = |text| b.line(text).1[0].entries[0];
    // The innermost comes first.
    let v = |at| b.lines.variables(at).into_iter().find(|v| v.name == "v" && !v.parts.is_empty()).map(|v| (read::name(&v.ty), v.parts.iter().any(|p| p.maybe))).unwrap();
    assert_eq!(v(at("let v = v as i64 + 100;")), ("int32_t".to_string(), false));
    assert_eq!(v(at("let v = v * 3;")), ("int64_t".to_string(), false));
    assert_eq!(v(at("v as i32")), ("int64_t".to_string(), false));
}

/// The list of functions agrees with what is asked about each.
#[test]
fn every_function_has_its_first_line() {
    for what in ["vs64", "o232", "rfast"] {
        let Some(b) = says(what) else { continue };
        let starts = b.lines.starts(&Token::default());
        assert!(starts.windows(2).all(|w| w[0].code.start < w[1].code.start));
        let mut own = 0;
        for s in &starts {
            if s.file == b.main_file() {
                let at = b.lines.at(s.code.start).unwrap_or_else(|| panic!("{what}: no line at {s:x?}"));
                assert_eq!((at.levels.last().unwrap().file, at.levels.last().unwrap().line), (s.file, s.line), "{what}: {s:x?}");
                own += 1;
            }
        }
        println!("{what}: {} functions, {own} in the program itself", starts.len());
        assert!(starts.len() > own && own >= 8, "{what}: {own} of {}", starts.len());
    }
}
