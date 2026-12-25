//! Names and types from real debug information: this test program's own, and small programs
//! built for the purpose. Downloads come from a server inside the test.
use hexed::{
    core::{
        buffer::Snapshot,
        jobs::{Job, Token},
    },
    re::{
        image::{self, Image, Symbol, SymbolKind},
        sym::{DebugState, Loaded, Options, PdbId, Source, debug},
        types::{Def, Field, Kind, Mark, Prim, Type},
    },
};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    mem::offset_of,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

struct Program {
    path: PathBuf,
    snap: Snapshot,
    image: Arc<Image>,
}

impl Program {
    fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = fs::read(&path).unwrap();
        let image = Arc::new(image::parse(&data).unwrap());
        Self { path, snap: Snapshot::from_vec(data), image }
    }
    fn wanted(&self) -> PdbId {
        debug::wanted(&self.snap, &self.image).expect("names a PDB")
    }
    fn load(&self, opts: &Options) -> Loaded {
        debug::load(&self.snap, &self.image, Some(&self.path), opts, &Token::default())
    }
    fn pdb(&self) -> PathBuf {
        self.path.with_file_name(self.wanted().name)
    }
}

/// An empty folder of this test's own.
fn folder(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("symbols-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn why(l: &Loaded) -> &str {
    match &l.state {
        DebugState::Failed { why, .. } => why,
        s => panic!("should have failed: {s:?}"),
    }
}

fn is_loaded(l: &Loaded) -> bool {
    matches!(l.state, DebugState::Loaded { .. })
}

fn def<'a>(l: &'a Loaded, name: &str) -> &'a Def {
    l.types.as_ref().expect("types").get(name).unwrap_or_else(|| panic!("no type {name}"))
}

fn fields(d: &Def) -> &[Field] {
    match &d.kind {
        Kind::Struct(f) | Kind::Union(f) => f,
        k => panic!("{} is {k:?}", d.name),
    }
}

fn field<'a>(d: &'a Def, name: &str) -> &'a Field {
    fields(d).iter().find(|f| &*f.name == name).unwrap_or_else(|| panic!("no {name} in {d:?}"))
}

fn symbol<'a>(l: &'a Loaded, name: &str) -> &'a Symbol {
    l.symbols.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no symbol {name}"))
}

fn mark<'a>(l: &'a Loaded, name: &str) -> &'a Mark {
    l.marks.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("no mark {name}"))
}

/// A small program with a small PDB, so that damaging it many times over is cheap.
static SMALL: LazyLock<Option<Program>> = LazyLock::new(|| {
    let d = folder("small");
    let source = d.join("small.rs");
    fs::write(&source, "#[inline(never)]\npub fn work(n: usize) -> usize { std::hint::black_box(n) * 3 }\nfn main() { println!(\"{}\", work(std::env::args().count())); }\n").unwrap();
    let exe = d.join("small.exe");
    let ok = Command::new("rustc").args(["-g", "--edition=2024", "-o"]).arg(&exe).arg(&source).status().is_ok_and(|s| s.success());
    (ok && cfg!(all(windows, target_env = "msvc"))).then(|| Program::open(exe))
});

macro_rules! need {
    ($e:expr, $what:expr) => {
        match $e {
            Some(v) => v,
            None => return eprintln!("skipped: needs {}", $what),
        }
    };
}

// This program's own symbols

#[repr(C)]
pub struct Inner {
    pub id: u16,
    pub level: u8,
}

#[repr(C)]
pub struct Fixture {
    pub flag: bool,
    pub inner: Inner,
    pub total: u64,
    pub table: [u32; 5],
    pub next: *const Fixture,
    pub ratio: f32,
}

// SAFETY: never written to, and `next` is null.
unsafe impl Sync for Fixture {}

pub static FIXTURE: Fixture = Fixture { flag: true, inner: Inner { id: 0x1234, level: 7 }, total: 0x1122_3344_5566_7788, table: [1, 2, 3, 4, 5], next: std::ptr::null(), ratio: 1.5 };

#[inline(never)]
pub fn known_function(f: &Fixture, n: usize) -> u64 {
    std::hint::black_box(f.total.wrapping_mul(n as u64 | 1).rotate_left(f.inner.level as u32))
}

#[inline(never)]
pub fn other_function(n: u32) -> u32 {
    std::hint::black_box(n ^ 0x5A5A_1234).wrapping_mul(31)
}

#[cfg(all(windows, target_env = "msvc"))]
#[test]
fn own_functions_types_and_globals_resolve() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> usize;
    }
    // SAFETY: null asks for the program itself.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as u64;
    assert_ne!(known_function(&FIXTURE, 3), other_function(5) as u64);

    let p = Program::open(std::env::current_exe().unwrap());
    let t = Instant::now();
    let l = p.load(&Options::default());
    let took = t.elapsed();
    let DebugState::Loaded { id, from, names, types } = &l.state else { panic!("{:?}", l.state) };
    eprintln!("{} MB of PDB, {names} names, {types} types in {took:?}", fs::metadata(from).unwrap().len() >> 20);
    assert_eq!(id.as_ref(), Some(&p.wanted()));
    assert!(*names > 1000 && *types > 100);

    // Where the program is loaded differs from where it asks to be.
    let va = |at: usize| at as u64 - base + p.image.base;
    let named = p.image.with_symbols(l.symbols.clone());
    for (at, name) in [(known_function as *const () as usize, "symbols::known_function"), (other_function as *const () as usize, "symbols::other_function")] {
        assert_eq!(named.name_at(va(at)), Some(name));
        let s = symbol(&l, name);
        assert_eq!((s.va, s.source, s.kind), (va(at), Source::Debug, SymbolKind::Symbol));
        assert!(s.size > 4, "{s:?}");
    }
    assert!(l.symbols.iter().any(|s| s.raw.as_ref().is_some_and(|r| r.starts_with("_ZN") || r.starts_with("_R"))));
    assert!(symbol(&l, "symbols::known_function").detail.contains("symbols::Fixture*"));

    let f = def(&l, "symbols::Fixture");
    assert_eq!((f.size as usize, f.align as usize), (size_of::<Fixture>(), align_of::<Fixture>()));
    for (name, at, ty) in [
        ("flag", offset_of!(Fixture, flag), Type::Prim(Prim::Bool(1))),
        ("inner", offset_of!(Fixture, inner), Type::Named("symbols::Inner".into())),
        ("total", offset_of!(Fixture, total), Type::Prim(Prim::Int(8, false))),
        ("table", offset_of!(Fixture, table), Type::Array(Box::new(Type::Prim(Prim::Int(4, false))), 5)),
        ("next", offset_of!(Fixture, next), Type::Pointer(Box::new(Type::Named("symbols::Fixture".into())))),
        ("ratio", offset_of!(Fixture, ratio), Type::Prim(Prim::Float(4))),
    ] {
        let got = field(f, name);
        assert_eq!((got.offset as usize, &got.ty, got.bits), (at, &ty, None), "{name}");
    }
    let inner = def(&l, "symbols::Inner");
    assert_eq!((inner.size, field(inner, "level").offset), (4, 2));

    let m = mark(&l, "symbols::FIXTURE");
    assert_eq!(m.ty, Type::Named("symbols::Fixture".into()));
    assert_eq!(m.range.end - m.range.start, size_of::<Fixture>() as u64);
    assert_eq!(p.image.offset_to_va(m.range.start), Some(va(&raw const FIXTURE as usize)));
    let at = m.range.start + offset_of!(Fixture, total) as u64;
    assert_eq!(*p.snap.slice(at..at + 8), 0x1122_3344_5566_7788u64.to_le_bytes());

    // Import slots keep the names the headers gave them.
    let import = p.image.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va != 0).unwrap();
    assert_eq!(named.name_at(import.va), Some(&*import.name));
    assert!(named.symbols.iter().all(|s| s.va == 0 || !s.name.starts_with("_ZN")), "mangled names remain");
}

#[test]
fn cancelling_stops_the_work() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let job = Job::spawn(|| {}, |t: &Token| t.clone());
    let token = job.token.clone();
    drop(job);
    assert!(token.cancelled());
    let l = debug::load(&small.snap, &small.image, Some(&small.path), &Options::default(), &token);
    assert!(l.symbols.is_empty() && l.state == DebugState::None);
}

// Finding the right file

/// Where the GUID sits in a PDB, right after the age that tools may change. Linkers can
/// leave old copies of a page behind, so there may be several.
fn guids(pdb: &[u8], id: &PdbId) -> Vec<usize> {
    let hex: Vec<u8> = (0..32).step_by(2).map(|i| u8::from_str_radix(&id.key[i..i + 2], 16).unwrap()).collect();
    let g = [hex[3], hex[2], hex[1], hex[0], hex[5], hex[4], hex[7], hex[6]].into_iter().chain(hex[8..].iter().copied()).collect::<Vec<_>>();
    // The stream starts with this version number, the time and the age.
    let v: Vec<usize> = memchr::memmem::find_iter(pdb, &g).filter(|at| *at >= 12 && pdb[at - 12..*at - 8] == 20000404u32.to_le_bytes()).collect();
    assert!(!v.is_empty(), "the PDB holds its GUID");
    v
}

#[test]
fn only_the_right_pdb_is_used() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let id = small.wanted();
    assert_eq!(id.name, "small.pdb");
    assert!(id.key.len() > 32 && id.key.bytes().all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(&c)), "{id:?}");
    let good = fs::read(small.pdb()).unwrap();
    let guid = guids(&good, &id);

    // The program alone. The path the linker recorded must not lead back to the original.
    let d = folder("find");
    // Nor is it a part of this project, in which the original lies.
    fs::create_dir_all(d.join(".git")).unwrap();
    let exe = d.join("game.exe");
    let mut bytes = fs::read(&small.path).unwrap();
    let path = memchr::memmem::rfind(&bytes, b"small.pdb\0").unwrap();
    let start = memchr::memmem::rfind(&bytes[..path], b"RSDS").unwrap() + 24;
    bytes[start..path + 9].fill(0);
    bytes[start..start + 9].copy_from_slice(b"small.pdb");
    fs::write(&exe, bytes).unwrap();
    let p = Program::open(&exe);
    assert_eq!(p.wanted(), PdbId { path: "small.pdb".into(), ..id.clone() });
    assert_eq!(p.load(&Options::default()).state, DebugState::Missing(p.wanted()));

    // A neighbour for another build is not used, and the right one elsewhere is found.
    let mut other = good.clone();
    guid.iter().for_each(|&g| other[g] ^= 0xFF);
    let near = d.join("small.pdb");
    fs::write(&near, &other).unwrap();
    let l = p.load(&Options::default());
    assert!(why(&l).contains("small.pdb") && why(&l).contains("different build"), "{}", why(&l));
    assert!(l.symbols.is_empty() && l.types.is_none());
    let store = d.join("store");
    let place = store.join("small.pdb").join(&id.key);
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("small.pdb"), &good).unwrap();
    for opts in [Options { folders: vec![store.clone()], ..Default::default() }, Options { folders: vec![place.clone()], ..Default::default() }, Options { cache: Some(store.clone()), ..Default::default() }] {
        let l = p.load(&opts);
        assert!(matches!(&l.state, DebugState::Loaded { from, .. } if *from == place.join("small.pdb")), "{:?}", l.state);
        assert!(l.symbols.iter().any(|s| s.name == "small::work"));
    }
    // Compressed, as `symstore /compress` leaves it.
    fs::remove_file(place.join("small.pdb")).unwrap();
    fs::write(place.join("small.pd_"), cabinet(&good)).unwrap();
    assert!(is_loaded(&p.load(&Options { cache: Some(store), ..Default::default() })));

    // One picked by hand is used all the same, and says what it is.
    let l = p.load(&Options { chosen: Some(near.clone()), ..Default::default() });
    let DebugState::Loaded { id: Some(own), .. } = &l.state else { panic!("{:?}", l.state) };
    assert_ne!(own.key, id.key);
    assert!(debug::mismatch(&l.state, Some(&id)).unwrap().contains("different build"));
    assert!(l.symbols.iter().any(|s| s.name == "small::work"));
    let l = p.load(&Options { chosen: Some(d.join("gone.pdb")), ..Default::default() });
    assert!(why(&l).contains("does not exist"));

    // Tools raise the age next to the GUID; only the linker's own age counts.
    let mut touched = good.clone();
    guid.iter().for_each(|&g| touched[g - 4] += 9);
    fs::write(d.join("game.pdb"), &touched).unwrap();
    let l = p.load(&Options::default());
    assert!(is_loaded(&l), "{:?}", l.state);
    assert_eq!(debug::mismatch(&l.state, Some(&p.wanted())), None);
    let mut relinked = good.clone();
    let headers: Vec<usize> = memchr::memmem::find_iter(&good, &[0xFF, 0xFF, 0xFF, 0xFF, 0x77, 0x09, 0x31, 0x01]).collect();
    headers.iter().for_each(|h| relinked[h + 8] += 1);
    fs::write(d.join("game.pdb"), &relinked).unwrap();
    assert!(why(&p.load(&Options::default())).contains("different build"));
}

#[test]
fn damaged_pdbs_fail_in_plain_words() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let good = fs::read(small.pdb()).unwrap();
    let d = folder("damaged");
    let try_it = |bytes: &[u8]| {
        let path = d.join("x.pdb");
        fs::write(&path, bytes).unwrap();
        let l = small.load(&Options { chosen: Some(path), ..Default::default() });
        if let DebugState::Failed { why, .. } = &l.state {
            assert!(why.starts_with("x.pdb could not be used: it "), "{why}");
        }
        l
    };
    assert!(is_loaded(&try_it(&good)));
    for (bytes, says) in [(&b""[..], "empty"), (b"MZ", "not a PDB"), (b"<html>not found</html>", "not a PDB"), (b"BSJB\x01\0\x01\0", ".NET"), (b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0", "")] {
        assert!(why(&try_it(bytes)).contains(says));
    }
    for cut in [0x40, 0x1000, 0x3000, good.len() / 4, good.len() / 2, good.len() - 0x2000] {
        let l = try_it(&good[..cut]);
        assert!(!l.symbols.is_empty() || !why(&l).is_empty(), "{cut}");
    }
    let t = Instant::now();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut rounds = 0;
    while rounds < 150 && t.elapsed() < Duration::from_secs(25) {
        let mut b = good.clone();
        for _ in 0..1 + rounds % 40 {
            let at = if rounds % 3 == 0 { random(0x3000) } else { random(b.len()) };
            b[at] = random(256) as u8;
        }
        // Whole pages swapped, as a hostile page list would have it.
        if rounds % 4 == 1 {
            let (from, to) = (random(b.len() >> 12) << 12, random(b.len() >> 12) << 12);
            b.copy_within(from..(from + 0x1000).min(good.len()), to.min(good.len() - 0x1000));
        }
        try_it(&b);
        rounds += 1;
    }
    assert!(rounds > 20, "only {rounds} rounds: loading damaged files is slow");
}

// Names without debug information

#[test]
fn header_names_become_readable() {
    let mangled = |name: &str, kind, va, detail: &str| Symbol { name: name.into(), kind, va, detail: detail.into(), ..Default::default() };
    let mut image = image::parse(&fs::read(std::env::current_exe().unwrap()).unwrap()).unwrap();
    image.symbols = vec![
        mangled("?go@Car@@QEAAXH@Z", SymbolKind::Import, image.base + 0x1000, "cars.dll"),
        mangled("_ZN3Car4stopEv", SymbolKind::Import, 0, ""),
        mangled("?start@Car@@QEAA_NXZ", SymbolKind::Export, image.base + 0x1010, ""),
        mangled("CreateFileW", SymbolKind::Import, image.base + 0x1020, "KERNEL32.dll"),
    ];
    let image = Arc::new(image);
    // Not a file with a PDB: the snapshot is empty.
    let l = debug::load(&Snapshot::from_vec(vec![]), &image, None, &Options::default(), &Token::default());
    assert_eq!(l.state, DebugState::None);
    let named = image.with_symbols(l.symbols);
    let mut got: Vec<_> = named.symbols.iter().map(|s| (&*s.name, s.kind, &*s.detail, s.raw.as_deref())).collect();
    got.sort_by_key(|g| g.0);
    assert_eq!(
        got,
        [
            ("Car::go", SymbolKind::Import, "cars.dll", Some("?go@Car@@QEAAXH@Z")),
            ("Car::start", SymbolKind::Export, "bool ()", Some("?start@Car@@QEAA_NXZ")),
            ("Car::stop", SymbolKind::Import, "()", Some("_ZN3Car4stopEv")),
            ("CreateFileW", SymbolKind::Import, "KERNEL32.dll", None),
        ]
    );
    assert_eq!(named.name_at(image.base + 0x1000), Some("Car::go"));
    assert_eq!(named.symbols.iter().filter(|s| s.source == Source::Debug).count(), 0);
}

/// MinGW, Go and Clang leave names in the file itself, in a table PE no longer uses.
#[test]
fn coff_symbol_tables_are_read() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let mut b = fs::read(&small.path).unwrap();
    let nt = u32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()) as usize;
    let at = b.len() as u32;
    let long = b"_ZN3Car4stopEv\0a_rather_long_c_name\0";
    let mut records = vec![];
    let mut add = |name: [u8; 8], value: u32, section: i16, class: u8| {
        records.extend_from_slice(&name);
        records.extend_from_slice(&value.to_le_bytes());
        records.extend_from_slice(&section.to_le_bytes());
        records.extend_from_slice(&[0x20, 0, class, 0]);
    };
    let text = |at: u32| [[0; 4], (4 + at).to_le_bytes()].concat().try_into().unwrap();
    add(*b".text\0\0\0", 0, 1, 3);
    add(*b"short\0\0\0", 0x10, 1, 2);
    add(text(0), 0x20, 1, 2);
    add(text(15), 0x30, 1, 3);
    add(*b"absolute", 5, -1, 2);
    add(*b"outside\0", 0x7FFF_FFFF, 1, 2);
    add(text(0xFFFF), 0x40, 1, 2);
    b[nt + 12..nt + 16].copy_from_slice(&at.to_le_bytes());
    b[nt + 16..nt + 20].copy_from_slice(&7u32.to_le_bytes());
    b.extend(&records);
    b.extend((long.len() as u32 + 4).to_le_bytes());
    b.extend(long);
    let image = Arc::new(image::parse(&b).unwrap());
    let l = debug::load(&Snapshot::from_vec(b), &image, None, &Options::default(), &Token::default());
    let start = image.sections.iter().find(|s| s.name == ".text").unwrap().va;
    let mut got: Vec<_> = l.symbols.iter().map(|s| (s.va - start, &*s.name, s.source)).collect();
    got.sort_unstable();
    assert_eq!(got, [(0x10, "short", Source::File), (0x20, "Car::stop", Source::File), (0x30, "a_rather_long_c_name", Source::File)]);
}

// Downloading

/// Pack one file the way symbol stores do.
fn cabinet(data: &[u8]) -> Vec<u8> {
    let mut b = cab::CabinetBuilder::new();
    b.add_folder(cab::CompressionType::MsZip).add_file("small.pdb");
    let mut w = b.build(std::io::Cursor::new(vec![])).unwrap();
    while let Some(mut f) = w.next_file().unwrap() {
        std::io::copy(&mut &data[..], &mut f).unwrap();
    }
    w.finish().unwrap().into_inner()
}

type Answer = Box<dyn Fn(&mut TcpStream) + Send + Sync>;
/// Path and headers of each request.
type Asked = Arc<Mutex<Vec<(String, Vec<String>)>>>;

/// Answers on 127.0.0.1 and remembers what it was asked.
struct Server {
    url: String,
    asked: Asked,
}

fn reply(status: &'static str, extra: String, body: Vec<u8>) -> Answer {
    Box::new(move |s| {
        let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = s.write_all(&body);
    })
}

impl Server {
    fn new(pages: Vec<(String, Answer)>) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked = Asked::default();
        let (log, pages) = (asked.clone(), Arc::new(pages.into_iter().collect::<HashMap<_, _>>()));
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (Ok(mut s), log, pages) = (s, log.clone(), pages.clone()) else { return };
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok);
                    let Some(first) = lines.next() else { return };
                    let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
                    let path = first.split(' ').nth(1).unwrap_or("").to_string();
                    assert!(first.starts_with("GET "), "{first}");
                    log.lock().unwrap().push((path.clone(), head));
                    match pages.get(&path) {
                        Some(answer) => answer(&mut s),
                        None => reply("404 Not Found", String::new(), b"no".to_vec())(&mut s),
                    }
                });
            }
        });
        Self { url, asked }
    }
    fn paths(&self) -> Vec<String> {
        self.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect()
    }
}

/// Files below `d` other than folders.
fn files(d: &Path) -> Vec<PathBuf> {
    fs::read_dir(d).into_iter().flatten().flatten().flat_map(|e| if e.path().is_dir() { files(&e.path()) } else { vec![e.path()] }).collect()
}

#[test]
fn downloads_verify_and_land_in_the_store() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let id = small.wanted();
    let good = fs::read(small.pdb()).unwrap();
    let base = format!("/sym/small.pdb/{}", id.key);

    // By way of a redirect.
    let cache = folder("cache");
    let server = Server::new(vec![(format!("{base}/small.pdb"), reply("302 Found", "Location: /blob/1\r\n".into(), vec![])), ("/blob/1".into(), reply("200 OK", String::new(), good.clone()))]);
    let token = Token::default();
    let at = debug::download(&id, &format!("{}/sym/", server.url), &cache, &token).unwrap();
    assert_eq!(at, cache.join("small.pdb").join(&id.key).join("small.pdb"));
    assert!(fs::read(&at).unwrap() == good);
    assert_eq!(files(&cache), std::slice::from_ref(&at));
    assert_eq!(token.progress(), Some(1.0));
    assert_eq!(server.paths(), [format!("{base}/small.pdb"), "/blob/1".into()]);
    // Nothing about the user or the file goes along.
    for (_, head) in server.asked.lock().unwrap().iter() {
        for h in head {
            let name = h.split(':').next().unwrap().to_ascii_lowercase();
            assert!(["host", "user-agent", "accept", "accept-encoding", "connection"].contains(&&*name), "{h}");
            assert!(name != "user-agent" || h.ends_with("symbol-client/1.0"), "{h}");
        }
    }
    // Loading finds it, and asking again does not go to the server.
    let l = debug::load(&small.snap, &small.image, None, &Options { cache: Some(cache.clone()), ..Default::default() }, &Token::default());
    assert!(is_loaded(&l), "{:?}", l.state);
    assert_eq!(debug::download(&id, &server.url, &cache, &token).unwrap(), at);
    assert_eq!(server.paths().len(), 2);

    // Compressed.
    let cache = folder("cache-packed");
    let server = Server::new(vec![(format!("{base}/small.pd_"), reply("200 OK", String::new(), cabinet(&good)))]);
    let at = debug::download(&id, &format!("{}/sym", server.url), &cache, &Token::default()).unwrap();
    assert!(fs::read(&at).unwrap() == good);
    assert_eq!(files(&cache), [at]);
}

#[test]
fn failed_downloads_say_why_and_leave_nothing() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let id = small.wanted();
    let good = fs::read(small.pdb()).unwrap();
    let mut other = good.clone();
    guids(&good, &id).iter().for_each(|&g| other[g] ^= 1);
    let page = format!("/small.pdb/{}/small.pdb", id.key);
    let short = good.clone();
    let cases: Vec<(&str, Vec<(String, Answer)>)> = vec![
        ("does not have small.pdb", vec![]),
        ("different build", vec![(page.clone(), reply("200 OK", String::new(), other))]),
        ("not a PDB", vec![(page.clone(), reply("200 OK", String::new(), b"<html>Sign in</html>".to_vec()))]),
        ("not a PDB", vec![(page.clone(), reply("200 OK", String::new(), vec![]))]),
        ("damaged", vec![(page.clone(), reply("200 OK", String::new(), good[..0x1000].to_vec()))]),
        ("error 503", vec![(page.clone(), reply("503 Busy", String::new(), vec![]))]),
        ("refuses", vec![(page.clone(), reply("403 Forbidden", String::new(), vec![]))]),
        ("elsewhere", vec![(page.clone(), reply("302 Found", format!("Location: {page}\r\n"), vec![]))]),
        (r"\\host\share\small.pdb", vec![(page.rsplit_once('/').unwrap().0.to_string() + "/file.ptr", reply("200 OK", String::new(), br"PATH:\\host\share\small.pdb".to_vec()))]),
        ("damaged archive", vec![(page.trim_end_matches('b').to_string() + "_", reply("200 OK", String::new(), { let mut c = cabinet(&short); let n = c.len(); c[n / 2..n / 2 + 64].fill(0xAA); c }))]),
        ("broke off", vec![(page.clone(), Box::new(move |s: &mut TcpStream| {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", short.len());
            let _ = s.write_all(&short[..short.len() / 2]);
        }) as Answer)]),
    ];
    for (i, (says, pages)) in cases.into_iter().enumerate() {
        let cache = folder(&format!("cache-bad{i}"));
        let server = Server::new(pages);
        let e = debug::download(&id, &server.url, &cache, &Token::default()).unwrap_err();
        assert!(e.contains(says), "wanted {says:?}, got {e:?}");
        assert!(files(&cache).is_empty(), "{says}: {:?}", files(&cache));
    }

    // Names and keys from hostile files never reach the network or the disk.
    let cache = folder("cache-evil");
    let server = Server::new(vec![]);
    let with = |name: &str, key: &str| PdbId { name: name.into(), path: String::new(), key: key.into() };
    for bad in [with(r"..\..\x.pdb", &id.key), with("../x.pdb", &id.key), with("..", &id.key), with("", &id.key), with("a:b.pdb", &id.key), with("CON", &id.key), with("x.pdb", r"..\..\..\0123456789012345678901234"), with("x.pdb", "12")] {
        assert!(debug::download(&bad, &server.url, &cache, &Token::default()).is_err(), "{bad:?}");
    }
    assert!(debug::download(&id, r"\\host\share", &cache, &Token::default()).is_err());
    assert!(server.paths().is_empty() && files(&cache).is_empty());
    // A server that cannot do TLS.
    let e = debug::download(&id, &server.url.replace("http:", "https:"), &cache, &Token::default()).unwrap_err();
    assert!(e.contains("No secure connection") || e.contains("cannot be reached"), "{e}");
    assert!(debug::download(&id, "http://127.0.0.1:1", &cache, &Token::default()).unwrap_err().contains("cannot be reached"));
}

#[test]
fn a_stalled_download_can_be_cancelled() {
    let small = need!(&*SMALL, "rustc for MSVC");
    let id = small.wanted();
    let cache = folder("cache-slow");
    let page = format!("/small.pdb/{}/small.pdb", id.key);
    let server = Server::new(vec![(page, Box::new(|s: &mut TcpStream| {
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nMicrosoft");
        std::thread::sleep(Duration::from_secs(20));
    }) as Answer)]);
    let (url, to) = (server.url.clone(), cache.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let job = Job::spawn(|| {}, move |t: &Token| {
        let _ = tx.send(debug::download(&id, &url, &to, t));
    });
    let t = Instant::now();
    while server.paths().is_empty() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(files(&cache).len(), 1);
    let t = Instant::now();
    drop(job);
    let e = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_err();
    assert!(e.contains("cancelled") && t.elapsed() < Duration::from_secs(2), "{e}, {:?}", t.elapsed());
    assert!(files(&cache).is_empty());
}

// C++

const HEADER: &str = r#"
typedef unsigned long DWORD;
typedef wchar_t WCHAR;
typedef long HRESULT;
typedef struct _GUID { unsigned long Data1; unsigned short Data2; unsigned short Data3; unsigned char Data4[8]; } GUID;
typedef struct _FILETIME { DWORD dwLowDateTime; DWORD dwHighDateTime; } FILETIME;
typedef struct { int x; short y; } POINT_ISH;
typedef struct HWND__* HWND;

namespace shop {
enum class Kind : unsigned char { None, Book, Toy = 9, Last = 0xFF };
enum Access { Read = 1, Write = 2, Execute = 4, All = 7 };
enum Signed { Minus = -1, Zero };

struct Base { virtual ~Base() {} virtual int price(int) { return 1; } int count; };
struct Other { double weight; };
struct Empty {};
#pragma pack(push, 1)
struct Packed { char tag; int value; short tail; };
#pragma pack(pop)

class Item : public Base, public Other, public Empty {
public:
    int price(int n) override { return n * 3; }
    static int made;
    struct Nested { int a; int b[2][3]; };
    unsigned low : 3;
    unsigned high : 13;
    unsigned : 0;
    unsigned next : 5;
    union { int number; float real; struct { short lo, hi; }; };
    Nested nested;
    Kind kind;
    Access access;
    GUID id;
    FILETIME when;
    WCHAR title[20];
    char code[8];
    int (*callback)(const char*, float);
    int Item::*member;
    Item* parent;
    HWND window;
    DWORD dwFlags;
    const Packed& packed;
    Item(const Packed& p) : Base(), low(1), high(2), next(3), number(4), kind(Kind::Toy), packed(p) {}
};
template <class T, int N> struct Pool { T items[N]; Pool* more; T take(int i) { return items[i]; } };
}

"#;

const BODY: &str = r#"
int shop::Item::made = 5;
shop::Packed g_packed = { 'x', 0x11223344, 7 };
shop::Item g_item(g_packed);
GUID g_id = { 0x12345678, 0x9ABC, 0xDEF0, { 1, 2, 3, 4, 5, 6, 7, 8 } };
WCHAR g_title[] = L"shop title";
const char* g_text = "a literal with spaces";
shop::Pool<int, 4> g_pool = { { 1, 2, 3, 4 }, 0 };
POINT_ISH g_point = { 3, 4 };
shop::Signed g_signed = shop::Minus;
static HWND g_window;
int g_many[3] = { 7, 8, 9 };

namespace { __declspec(noinline) int hidden(int a) { return a ^ g_many[1]; } }
__declspec(noinline) int shop_sum(const shop::Item& item, POINT_ISH* p, HWND w) { g_window = w; return item.number + p->x + (int)item.kind + item.access; }
extern "C" __declspec(dllexport) __declspec(noinline) int __stdcall plain_c(int a, int b) { return a - b * 2; }
extern "C" int start() {
    return shop_sum(g_item, &g_point, 0) + g_pool.take(2) + hidden(3) + plain_c(1, 2) + g_item.price(4) + (int)g_signed + g_text[1] + g_title[2] + (int)g_id.Data1 + shop::Item::made;
}
"#;

/// Build the C++ above. `None` without Visual Studio. It uses no headers or libraries, so
/// the compiler runs without the slow setup scripts.
#[cfg(windows)]
fn build_cpp(name: &str, target: &str, flags: &[&str], link: &[&str]) -> Option<Program> {
    let vswhere = r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe";
    let out = Command::new(vswhere).args(["-latest", "-products", "*", "-property", "installationPath"]).output().ok()?;
    let vs = String::from_utf8(out.stdout).ok()?;
    let tools = fs::read_dir(Path::new(vs.trim()).join(r"VC\Tools\MSVC")).ok()?.flatten().map(|e| e.path().join(r"bin\Hostx64")).filter(|p| p.join(target).join("cl.exe").exists()).max()?;
    let d = folder(name);
    let size = if target == "x64" { "unsigned long long" } else { "unsigned int" };
    fs::write(d.join("fixture.cpp"), format!("{HEADER}{BODY}\nextern \"C\" int _fltused = 0;\nextern \"C\" int atexit(void (*)()) {{ return 0; }}\nextern \"C\" int __cdecl _purecall() {{ return 0; }}\nvoid __cdecl operator delete(void*, {size}) {{}}\n")).unwrap();
    // The 32-bit tools borrow libraries from the 64-bit ones.
    let path = std::env::join_paths([tools.join(target), tools.join("x64")].into_iter().chain(std::env::split_paths(&std::env::var_os("PATH")?))).ok()?;
    let out = Command::new(tools.join(target).join("cl.exe")).args(["/nologo", "/Z7", "/GS-", "/GR-"]).args(flags).args(["fixture.cpp", "/link", "/DEBUG:FULL", "/NODEFAULTLIB", "/ENTRY:start", "/SUBSYSTEM:CONSOLE"]).args(link).env("PATH", path).current_dir(&d).output().ok()?;
    assert!(out.status.success(), "{} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Some(Program::open(d.join("fixture.exe")))
}

#[cfg(windows)]
#[test]
fn cpp_types_and_names() {
    let p = need!(build_cpp("cpp64", "x64", &["/Od"], &["/INCREMENTAL"]), "Visual Studio");
    let l = p.load(&Options::default());
    assert!(is_loaded(&l), "{:?}", l.state);
    let int = |n, s| Type::Prim(Prim::Int(n, s));
    let named = |n: &str| Type::Named(n.into());
    let to = |t| Type::Pointer(Box::new(t));
    let array = |t, n| Type::Array(Box::new(t), n);

    let item = def(&l, "shop::Item");
    let base = def(&l, "shop::Base");
    assert_eq!((base.size, base.align, field(base, "__vfptr").offset, field(base, "count").offset), (16, 8, 0, 8));
    for (name, at, ty, bits) in [
        ("Base", 0, named("shop::Base"), None),
        ("Other", 16, named("shop::Other"), None),
        ("low", 24, int(4, false), Some((0, 3))),
        ("high", 24, int(4, false), Some((3, 13))),
        ("next", 28, int(4, false), Some((0, 5))),
        ("number", 32, int(4, true), None),
        ("real", 32, Type::Prim(Prim::Float(4)), None),
        ("lo", 32, int(2, true), None),
        ("hi", 34, int(2, true), None),
        ("nested", 36, named("shop::Item::Nested"), None),
        ("kind", 64, named("shop::Kind"), None),
        ("access", 68, named("shop::Access"), None),
        ("id", 72, named("_GUID"), None),
        ("when", 88, named("_FILETIME"), None),
        ("title", 96, array(Type::Prim(Prim::Char(2)), 20), None),
        ("code", 136, array(Type::Prim(Prim::Char(1)), 8), None),
        ("callback", 144, to(Type::Function), None),
        ("member", 152, Type::Prim(Prim::Hex(4)), None),
        ("parent", 160, to(named("shop::Item")), None),
        ("window", 168, to(named("HWND__")), None),
        ("dwFlags", 176, Type::Prim(Prim::Hex(4)), None),
        ("packed", 184, to(named("shop::Packed")), None),
    ] {
        let f = field(item, name);
        assert_eq!((f.offset, &f.ty, f.bits), (at, &ty, bits), "{name}");
    }
    assert_eq!((item.size, item.align), (192, 8));
    assert!(fields(item).iter().all(|f| !["Empty", "made", "__vfptr"].contains(&&*f.name)), "{item:?}");
    assert_eq!(field(def(&l, "shop::Item::Nested"), "b").ty, array(array(int(4, true), 3), 2));
    let packed = def(&l, "shop::Packed");
    assert_eq!((packed.size, packed.align, field(packed, "value").offset, field(packed, "tail").offset), (7, 1, 1, 5));

    let values = |name: &str| match &def(&l, name).kind {
        Kind::Enum { flags, values } => (def(&l, name).size, *flags, values.iter().map(|v| (v.0.to_string(), v.1)).collect::<Vec<_>>()),
        k => panic!("{k:?}"),
    };
    let list = |v: &[(&str, u64)]| v.iter().map(|v| (v.0.to_string(), v.1)).collect::<Vec<_>>();
    assert_eq!(values("shop::Kind"), (1, false, list(&[("None", 0), ("Book", 1), ("Toy", 9), ("Last", 0xFF)])));
    assert_eq!(values("shop::Access"), (4, true, list(&[("Read", 1), ("Write", 2), ("Execute", 4), ("All", 7)])));
    assert_eq!(values("shop::Signed"), (4, false, list(&[("Minus", 0xFFFF_FFFF), ("Zero", 0)])));

    assert_eq!((&def(&l, "_GUID").kind, def(&l, "_GUID").size), (&Kind::Alias(Type::Prim(Prim::Guid)), 16));
    assert_eq!(def(&l, "_FILETIME").kind, Kind::Alias(Type::Prim(Prim::FileTime)));
    // A struct that only its typedef names.
    assert_eq!(fields(def(&l, "POINT_ISH")).len(), 2);
    let pool = def(&l, "shop::Pool<int, 4>");
    assert_eq!((pool.size, field(pool, "items").offset, field(pool, "more").offset), (24, 0, 16));

    for (name, ty, bytes) in [
        ("g_packed", named("shop::Packed"), &b"x\x44\x33\x22\x11\x07\0"[..]),
        ("g_id", named("_GUID"), b"\x78\x56\x34\x12\xBC\x9A\xF0\xDE\x01\x02\x03\x04\x05\x06\x07\x08"),
        ("g_title", array(Type::Prim(Prim::Char(2)), 11), b"s\0h\0o\0p\0 \0t\0i\0t\0l\0e\0\0\0"),
        ("g_point", named("POINT_ISH"), b"\x03\0\0\0\x04\0\0\0"),
        ("shop::Item::made", int(4, true), b"\x05\0\0\0"),
        ("g_many", array(int(4, true), 3), b"\x07\0\0\0\x08\0\0\0\x09\0\0\0"),
    ] {
        let m = mark(&l, name);
        assert_eq!(m.ty, ty, "{name}");
        assert_eq!(&*p.snap.slice(m.range.clone()), bytes, "{name}");
    }
    // Nothing in the file backs these.
    assert!(l.marks.iter().all(|m| m.name != "g_window" && m.name != "g_item"));

    let sum = symbol(&l, "shop_sum");
    assert_eq!(sum.detail, "int (const shop::Item&, POINT_ISH*, HWND__*)");
    assert_eq!(sum.raw.as_deref().map(|r| r.starts_with("?shop_sum@@YAH")), Some(true));
    assert_eq!(symbol(&l, "shop::Item::price").detail, "int (int)");
    assert_eq!(symbol(&l, "shop::Pool<int, 4>::take").detail, "int (int)");
    assert_eq!(symbol(&l, "`anonymous namespace'::hidden").detail, "int (int)");
    assert_eq!(symbol(&l, "plain_c").detail, "int (int, int)");
    assert!(symbol(&l, "shop::Item::`vftable'").raw.is_some());
    // Linking incrementally puts a jump in front of every function.
    let jump = symbol(&l, "j_shop_sum");
    let at = p.image.va_to_offset(jump.va).unwrap();
    let b = p.snap.slice(at..at + 5);
    assert_eq!((b[0], jump.va + 5 + u32::from_le_bytes([b[1], b[2], b[3], b[4]]) as u64), (0xE9, sum.va));
    // One name for each address.
    let mut at: Vec<u64> = l.symbols.iter().filter(|s| s.source == Source::Debug).map(|s| s.va).collect();
    let n = at.len();
    at.sort_unstable();
    at.dedup();
    assert_eq!(at.len(), n);
    // The export is that jump, and keeps its name.
    let all = p.image.with_symbols(l.symbols.clone());
    let c: Vec<_> = all.symbols.iter().filter(|s| s.name.ends_with("plain_c")).map(|s| (&*s.name, s.kind)).collect();
    assert_eq!(c, [("plain_c", SymbolKind::Export), ("plain_c", SymbolKind::Symbol)]);
}

#[cfg(windows)]
#[test]
fn cpp_for_32_bits() {
    let p = need!(build_cpp("cpp32", "x86", &["/O2", "/Gy"], &["/OPT:REF", "/OPT:ICF", "/INCREMENTAL:NO"]), "Visual Studio with x86 tools");
    assert_eq!(p.image.format, "PE32");
    let l = p.load(&Options::default());
    assert!(is_loaded(&l), "{:?}", l.state);
    let item = def(&l, "shop::Item");
    assert_eq!(l.types.as_ref().unwrap().ptr, 4);
    assert_eq!((field(item, "parent").ty.clone(), field(item, "packed").offset - field(item, "parent").offset), (Type::Pointer(Box::new(Type::Named("shop::Item".into()))), 12));
    // C names lose the decoration that 32-bit Windows gives them.
    let c = symbol(&l, "plain_c");
    assert_eq!((c.raw.as_deref(), &*c.detail), (Some("_plain_c@8"), "int __stdcall (int, int)"));
    assert_eq!(symbol(&l, "start").raw.as_deref(), Some("_start"));
    assert_eq!(symbol(&l, "\"a literal with spaces\"").detail, "string");
    // So does the export, which stays one.
    let named = p.image.with_symbols(l.symbols.clone());
    let export: Vec<_> = named.symbols.iter().filter(|s| s.va == c.va).map(|s| (&*s.name, s.kind, s.source)).collect();
    assert_eq!(export, [("plain_c", SymbolKind::Export, Source::Debug)]);
    assert!(l.symbols.iter().all(|s| !s.name.starts_with('?')), "{:?}", l.symbols.iter().find(|s| s.name.starts_with('?')));
}
