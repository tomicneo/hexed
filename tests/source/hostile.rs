//! PDBs and texts that nobody would write by accident: every question has an answer, soon and without
//! much memory.
use super::*;
use hexed::re::source::Where;
use iced_x86::Register;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// Counts what is allocated, for `memory_alone`.
struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
// SAFETY: everything is left to `System`.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PEAK.fetch_max(NOW.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        PEAK.fetch_max(NOW.fetch_add(new, Relaxed) + new, Relaxed);
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.realloc(p, l, new) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

/// Does something, and gives how many megabytes more there are afterwards and at most on the way.
fn memory<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    let before = NOW.load(Relaxed);
    PEAK.store(before, Relaxed);
    let out = f();
    let more = |n: usize| n.saturating_sub(before) >> 20;
    (out, more(NOW.load(Relaxed)), more(PEAK.load(Relaxed)))
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}
fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap()) as usize
}
fn put32(b: &mut [u8], at: usize, n: usize) {
    b[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
}

/// The streams of a PDB, to be changed and written again.
#[derive(Clone)]
struct Msf(Vec<Vec<u8>>);

impl Msf {
    fn read(d: &[u8]) -> Self {
        let (bs, dir, map) = (u32_at(d, 32), u32_at(d, 44), u32_at(d, 52));
        let pages = |n: usize| n.div_ceil(bs);
        let mut directory = vec![];
        for i in 0..pages(dir) {
            let p = u32_at(d, map * bs + i * 4) * bs;
            directory.extend_from_slice(&d[p..p + bs]);
        }
        let n = u32_at(&directory, 0);
        let mut at = 4 + n * 4;
        Self((0..n).map(|i| {
            let size = Some(u32_at(&directory, 4 + i * 4)).filter(|s| *s != 0xFFFF_FFFF).unwrap_or(0);
            let mut out = vec![];
            for _ in 0..pages(size) {
                let p = u32_at(&directory, at) * bs;
                out.extend_from_slice(&d[p..(p + bs).min(d.len())]);
                at += 4;
            }
            out.truncate(size);
            out
        }).collect())
    }
    fn write(&self) -> Vec<u8> {
        const BS: usize = 4096;
        let mut out = vec![0u8; BS * 3];
        let mut dir = (self.0.len() as u32).to_le_bytes().to_vec();
        self.0.iter().for_each(|s| dir.extend((s.len() as u32).to_le_bytes()));
        let add = |out: &mut Vec<u8>, s: &[u8], list: &mut Vec<u8>| {
            for c in s.chunks(BS) {
                list.extend(((out.len() / BS) as u32).to_le_bytes());
                out.extend_from_slice(c);
                out.resize(out.len().next_multiple_of(BS), 0);
            }
        };
        for s in &self.0 {
            add(&mut out, s, &mut dir);
        }
        let mut map = vec![];
        add(&mut out, &dir, &mut map);
        let at = out.len() / BS;
        out.extend_from_slice(&map);
        out.resize(out.len().next_multiple_of(BS), 0);
        out[..32].copy_from_slice(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0");
        let blocks = out.len() / BS;
        for (i, n) in [BS, 1, blocks, dir.len(), 0, at].into_iter().enumerate() {
            put32(&mut out, 32 + i * 4, n);
        }
        out
    }
    fn dbi(&self) -> &[u8] {
        &self.0[3]
    }
    /// Where the record of each module starts.
    fn modules(&self) -> Vec<usize> {
        let (d, mut at, mut out) = (self.dbi(), 64, vec![]);
        let end = 64 + u32_at(d, 24);
        while at < end {
            out.push(at);
            at += 64;
            for _ in 0..2 {
                at += d[at..].iter().position(|b| *b == 0).unwrap() + 1;
            }
            at = at.next_multiple_of(4);
        }
        out
    }
    /// Symbols, old lines, lines.
    fn sizes(&self, module: usize) -> (usize, [usize; 3]) {
        let (d, at) = (self.dbi(), self.modules()[module]);
        (u16_at(d, at + 34), [u32_at(d, at + 36), u32_at(d, at + 40), u32_at(d, at + 44)])
    }
    fn set(&mut self, module: usize, symbols: &[u8], lines: &[u8]) {
        let (stream, _) = self.sizes(module);
        let at = self.modules()[module];
        self.0[stream] = [&4u32.to_le_bytes()[..], symbols, lines, &[0; 4]].concat();
        put32(&mut self.0[3], at + 36, symbols.len() + 4);
        put32(&mut self.0[3], at + 40, 0);
        put32(&mut self.0[3], at + 44, lines.len());
    }
    /// Replace the list of files: how many each module has, their offsets, and the names.
    fn set_files(&mut self, counts: &[u16], offsets: &[u32], names: &[u8]) {
        let d = self.dbi().to_vec();
        let start = 64 + u32_at(&d, 24) + u32_at(&d, 28) + u32_at(&d, 32);
        let old = u32_at(&d, 36);
        let mut new = vec![];
        new.extend((counts.len() as u16).to_le_bytes());
        new.extend(1u16.to_le_bytes());
        counts.iter().for_each(|_| new.extend(0u16.to_le_bytes()));
        counts.iter().for_each(|c| new.extend(c.to_le_bytes()));
        offsets.iter().for_each(|o| new.extend(o.to_le_bytes()));
        new.extend_from_slice(names);
        new.resize(new.len().next_multiple_of(4), 0);
        let mut out = [&d[..start], &new, &d[start + old..]].concat();
        put32(&mut out, 36, new.len());
        self.0[3] = out;
    }
    fn section(lines: &[u8], kind: u32) -> Vec<u8> {
        let mut at = 0;
        while at + 8 <= lines.len() {
            let n = u32_at(lines, at + 4);
            if u32_at(lines, at) == kind as usize {
                return lines[at..at + 8 + n.next_multiple_of(4)].to_vec();
            }
            at += 8 + n.next_multiple_of(4);
        }
        vec![]
    }
}

fn piece(kind: u32, body: Vec<u8>) -> Vec<u8> {
    let mut out = [kind.to_le_bytes(), (body.len() as u32).to_le_bytes()].concat();
    out.extend(body);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}
fn record(kind: u16, body: &[u8]) -> Vec<u8> {
    [&(body.len() as u16 + 2).to_le_bytes()[..], &kind.to_le_bytes(), body].concat()
}
fn words(n: &[u32]) -> Vec<u8> {
    n.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// The PDB of the unoptimised program, to be changed.
struct Made {
    b: &'static Built,
    good: Msf,
    /// The module with the functions of the fixture.
    module: usize,
    /// Section, offset and length of `inlines`.
    at: (u16, u32, u32),
    rva: u32,
    file: FileId,
}

static F: LazyLock<Made> = LazyLock::new(|| {
    let b = ALL.iter().find(|b| b.what == "slow64").unwrap();
    let good = Msf::read(&fs::read(b.path.with_file_name(debug::wanted(&b.snap, &b.image).unwrap().name)).unwrap());
    let (module, proc) = (0..good.modules().len())
        .find_map(|m| {
            let (s, sizes) = good.sizes(m);
            let sym = good.0.get(s)?.get(..sizes[0])?;
            let mut at = 4;
            while at + 4 < sym.len() {
                let n = u16_at(sym, at) + 2;
                if matches!(u16_at(sym, at + 2), 0x110F | 0x1110 | 0x1146 | 0x1147) && sym[at + 39..at + n].starts_with(b"inlines\0") {
                    return Some((m, sym[at..at + n].to_vec()));
                }
                at += n;
            }
            None
        })
        .unwrap();
    let at = (u16_at(&proc, 36) as u16, u32_at(&proc, 32) as u32, u32_at(&proc, 16) as u32);
    let first = b.image.sections.iter().position(|s| s.name != "headers").unwrap();
    let rva = (b.image.sections[first + at.0 as usize - 1].va - b.image.base) as u32 + at.1;
    let level = b.lines.at(rva).unwrap().levels[0].clone();
    assert_eq!(level.function, "inlines");
    let made = Made { b, good, module, at, rva, file: level.file };
    // What is written here is read as it is meant.
    let l = made.open("mine", &made.with(&made.proc("mine", 0), &made.rows(at.1, at.2, &[(0, 7)]))).unwrap();
    let got = l.at(rva).unwrap().levels[0].clone();
    assert_eq!((got.function.as_str(), got.line, got.file), ("mine", 7, made.file));
    made
});

const END: [u8; 4] = [2, 0, 6, 0];

impl Made {
    fn open(&self, name: &str, msf: &Msf) -> Result<Lines, String> {
        let to = self.b.path.with_file_name(format!("made-{name}.pdb"));
        fs::write(&to, msf.write()).unwrap();
        Lines::open(&to, &self.b.snap, &self.b.image, &Token::default())
    }
    /// With these symbols, that do not end the function, and these lines in the module.
    fn with(&self, symbols: &[u8], lines: &[u8]) -> Msf {
        let mut m = self.good.clone();
        m.set(self.module, &[symbols, &END].concat(), &[&self.sums().0, lines].concat());
        m
    }
    fn proc(&self, name: &str, flags: u8) -> Vec<u8> {
        self.proc_at(name, flags, self.at.1, self.at.2)
    }
    fn proc_at(&self, name: &str, flags: u8, offset: u32, len: u32) -> Vec<u8> {
        let mut b = words(&[0, 0, 0, len, 1, len - 1, 0, offset]);
        b.extend(self.at.0.to_le_bytes());
        b.push(flags);
        b.extend(name.as_bytes());
        b.push(0);
        record(0x110F, &b)
    }
    /// The checksums of the module as they were, and the number of the file with the functions.
    fn sums(&self) -> (Vec<u8>, u32) {
        let (s, sizes) = self.good.sizes(self.module);
        let c13 = &self.good.0[s][sizes[0] + sizes[1]..][..sizes[2]];
        let rows = Msf::section(c13, 0xF2);
        (Msf::section(c13, 0xF4), u32_at(&rows, 8 + 12) as u32)
    }
    fn rows(&self, offset: u32, len: u32, rows: &[(u32, u32)]) -> Vec<u8> {
        let mut b = words(&[offset]);
        b.extend(self.at.0.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(words(&[len, self.sums().1, rows.len() as u32, 12 + rows.len() as u32 * 8]));
        rows.iter().for_each(|r| b.extend(words(&[r.0, r.1])));
        piece(0xF2, b)
    }
    fn line(&self) -> Vec<u8> {
        self.rows(self.at.1, self.at.2, &[(0, 7)])
    }
    /// More than three hundred modules that all name one stream with very many lines.
    fn shared(&self) -> Msf {
        let rows: Vec<(u32, u32)> = (0..200_000).map(|i| (i % self.at.2, i % 1000 + 1)).collect();
        let mut m = self.with(&self.proc("mine", 0), &self.rows(self.at.1, self.at.2, &rows));
        let at = m.modules()[self.module];
        let one = [&m.0[3][at..at + 64], b"a\0a\0"].concat();
        let end = 64 + u32_at(m.dbi(), 24);
        let mut d = [&m.dbi()[..end], &one.repeat(100), &m.dbi()[end..]].concat();
        put32(&mut d, 24, end - 64 + one.len() * 100);
        m.0[3] = d;
        let count = m.modules().len();
        m.set_files(&vec![1; count], &vec![0; count], &[self.b.lines.files()[self.file as usize].as_bytes(), &[0]].concat());
        m
    }
}

#[track_caller]
fn soon<T>(what: &str, limit: Duration, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let out = f();
    println!("{what}: {:?}", t.elapsed());
    assert!(t.elapsed() < limit, "{what} took {:?}", t.elapsed());
    out
}

/// None of these may take time with the square of what is in the PDB. The limits are a tenth of what it
/// took when it did, or less, and ten times what it takes.
#[test]
fn large_modules_are_quick() {
    let n = 40_000usize;
    let limit = Duration::from_millis(400);
    let var = record(0x113E, &[&words(&[0x74])[..], &[0, 0], b"v\0"].concat());
    let l = F.open("places", &F.with(&[F.proc("mine", 0x80), var, record(0x1144, &words(&[8])).repeat(n * 2)].concat(), &F.line())).unwrap();
    l.at(F.rva);
    assert_eq!(soon("a variable with 80000 places", limit, || l.variables(F.rva + 8).len()), 1);

    let l = F.open("deep", &F.with(&[F.proc("mine", 0), record(0x114D, &words(&[0, 0, 0x1000])).repeat(n), record(0x7777, &[]).repeat(n * 5)].concat(), &F.line())).unwrap();
    assert!(soon("40000 open scopes with 200000 records", limit, || l.at(F.rva)).is_some());

    let site = record(0x114D, &[&words(&[0, 0, 0x1000])[..], &[3, 0, 4, 16]].concat());
    let l = F.open("inlined", &F.with(&[F.proc("mine", 0), site.repeat(n / 2), record(0x114E, &[]).repeat(n / 2)].concat(), &[F.line(), piece(0xF6, words(&[0, 0x1000, F.sums().1, 5]))].concat())).unwrap();
    let levels = soon("20000 inlined functions in each other", limit, || l.at(F.rva)).unwrap().levels.len();
    assert!((2..=256).contains(&levels), "{levels}");

    let each: Vec<(u32, u32)> = (0..10).map(|i| (i, i + 1)).collect();
    let l = F.open("functions", &F.with(&F.proc("mine", 0), &(0..n as u32).flat_map(|i| F.rows(i * 10 % 60_000, 10, &each)).collect::<Vec<_>>())).unwrap();
    assert!(soon("lines of 40000 functions", limit, || l.at(F.rva)).is_some());
}

/// Damaged records can say that an address is in a register that holds none.
#[test]
fn only_registers_with_addresses_lead_to_memory() {
    let var = record(0x113E, &[&words(&[0x74])[..], &[0, 0], b"v\0"].concat());
    let place = |kind: u16, register: u16| {
        let mut b = [&register.to_le_bytes()[..], &[0, 0], &words(&[16])].concat();
        if kind == 0x1177 {
            b.extend(words(&[4]));
        }
        b.extend(words(&[F.at.1]));
        b.extend(F.at.0.to_le_bytes());
        b.extend((F.at.2 as u16).to_le_bytes());
        let l = F.open("base", &F.with(&[F.proc("mine", 0x80), var.clone(), record(kind, &b)].concat(), &F.line())).unwrap();
        let v = l.variables(F.rva + 8).remove(0);
        (v.lost, v.parts.first().map(|p| p.at))
    };
    // CV_AMD64_RAX and CV_AMD64_XMM0
    assert_eq!(place(0x1145, 328), (false, Some(Where::Memory(Register::RAX, 16))));
    assert_eq!(place(0x1177, 328), (false, Some(Where::Behind(Register::RAX, 16, 4))));
    assert_eq!(place(0x1145, 154), (true, None));
    assert_eq!(place(0x1177, 154), (true, None));
}

/// File names that begin in the middle of others could make gigabytes of a small PDB.
#[test]
fn file_names_that_overlap_are_none() {
    let mut m = F.good.clone();
    let mut counts = vec![0u16; m.modules().len()];
    counts[0] = 4000;
    m.set_files(&counts, &(0..4000).collect::<Vec<_>>(), &[vec![b'a'; 900], vec![0]].concat());
    let files = F.open("names", &m).map_or(vec![], |l| l.files().to_vec());
    assert!(files.len() <= 2, "{} files", files.len());
}

/// A linker, a scanner or a debugger can have the PDB for a moment.
#[test]
fn a_pdb_that_was_locked_is_read_later() {
    let l = F.open("locked", &F.good).unwrap();
    let path = F.b.path.with_file_name("made-locked.pdb");
    let lock = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&path).unwrap();
    assert!(l.at(F.rva).is_none() && l.problem().is_some());
    drop(lock);
    assert_eq!((l.at(F.rva).unwrap().levels[0].function.as_str(), l.problem()), ("inlines", None));
    assert_eq!(l.variables(F.rva + F.at.2 / 2).len(), F.b.lines.variables(F.rva + F.at.2 / 2).len());
}

/// Everything a view asks, at some places.
fn ask(l: &Lines, some: &[u32]) {
    for &at in some {
        if let Some(a) = l.at(at) {
            for i in 0..a.levels.len().min(40) + 1 {
                l.statement(at, i, false);
                l.statement(at, i, true);
            }
            a.over(1);
            l.of(a.levels[0].file, a.levels[0].line);
            l.coded(a.levels[0].file);
            l.source(a.levels[0].file);
        }
        for v in l.variables(at) {
            v.bytes(0x1000, |_| Some(5), |_, _| true);
            v.address(0x1000, |_| Some(5), |_, _| true);
        }
        l.ready(at);
        if let Some((_, r)) = l.function(at) {
            l.ready(r.start);
            l.slots(F.b.image.base + r.start as u64);
        }
    }
    l.definition("Point");
    l.source(u32::MAX);
    l.of(u32::MAX, 0);
    l.coded(u32::MAX);
}

/// Records of every kind with nonsense in them, in any order.
#[test]
fn nonsense_in_every_record() {
    let mut seed = 99u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let (sums, file) = F.sums();
    let odd = [0u32, 1, 2, 0x7F, 0x80, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0, 0xF0_0F00, 0xFE_EFEE, 0x1000];
    let some: Vec<u32> = (0..12).map(|i| F.rva + i * F.at.2 / 12).chain([0, F.rva - 1, F.rva + F.at.2, u32::MAX, u32::MAX - 1]).collect();
    let mut answers = 0;
    for round in 0..200 {
        let num = |next: &mut dyn FnMut(u64) -> u64| match next(4) {
            0 => odd[next(odd.len() as u64) as usize],
            1 => F.at.1.wrapping_add(next(F.at.2 as u64 * 2) as u32).wrapping_sub(20),
            2 => next(64) as u32,
            _ => next(F.at.2 as u64) as u32,
        };
        let mut symbols = vec![];
        for _ in 0..next(60) {
            match next(12) {
                0 | 1 => symbols.extend(if next(2) == 0 { F.proc("mine", next(256) as u8) } else { F.proc_at("other", next(256) as u8, num(&mut next), num(&mut next).max(2)) }),
                2 => symbols.extend(record(0x114D, &[&words(&[0, 0, 0x1000 + next(4) as u32])[..], &(0..next(40)).map(|_| [next(14) as u8, next(256) as u8][next(2) as usize]).collect::<Vec<_>>()].concat())),
                3 => symbols.extend(record(0x114E, &[])),
                4 => symbols.extend(END),
                5 => symbols.extend(record(0x113E, &[&words(&[num(&mut next)])[..], &[next(8) as u8, 0], b"v\0"].concat())),
                6 => symbols.extend(record(0x1012, &words(&(0..8).map(|_| num(&mut next)).collect::<Vec<_>>())[..26 + next(6) as usize])),
                7 => symbols.extend(record(0x1103, &[&words(&[0, 0, num(&mut next), num(&mut next)])[..], &F.at.0.to_le_bytes(), &[0]].concat())),
                _ => {
                    let kind = [0x1141u16, 0x1142, 0x1143, 0x1144, 0x1145, 0x1177, 0x1111, 0x110B, 0x1106, 0x110C, 0x1107][next(11) as usize];
                    let mut b = words(&(0..1 + next(6)).map(|_| num(&mut next)).collect::<Vec<_>>());
                    if next(2) == 0 {
                        b = [(next(400) as u16).to_le_bytes(), [0, 0]].concat();
                        if matches!(kind, 0x1143 | 0x1145 | 0x1177) { b.extend(words(&[num(&mut next)])); }
                        if kind == 0x1177 { b.extend(words(&[num(&mut next)])); }
                        b.extend(words(&[F.at.1 + next(F.at.2 as u64) as u32]));
                        b.extend(F.at.0.to_le_bytes());
                        b.extend((next(200) as u16).to_le_bytes());
                        (0..next(6)).for_each(|_| b.extend((next(100) as u16).to_le_bytes()));
                    }
                    b.extend(b"n\0");
                    symbols.extend(record(kind, &b));
                }
            }
        }
        let mut lines = sums.clone();
        for _ in 0..next(8) {
            let rows: Vec<(u32, u32)> = (0..next(30)).map(|_| (num(&mut next), num(&mut next))).collect();
            let (o, n) = if next(2) == 0 { (F.at.1, F.at.2) } else { (num(&mut next), num(&mut next)) };
            let mut r = F.rows(o, n, &rows);
            if next(4) == 0 && r.len() > 28 {
                let v = num(&mut next);
                put32(&mut r, 24, v as usize);
            }
            if next(6) == 0 {
                let v = num(&mut next);
                put32(&mut r, 4, v as usize);
            }
            lines.extend(r);
        }
        lines.extend(piece(0xF6, words(&[next(3) as u32, 0x1000, file, num(&mut next), 0x1001, num(&mut next), 5, 0x1002, file, num(&mut next)])));
        let mut m = F.good.clone();
        m.set(F.module, &symbols, &lines);
        let l = F.open("nonsense", &m).unwrap();
        ask(&l, &some);
        answers += some.iter().filter(|a| l.at(**a).is_some()).count();
        assert_eq!(l.problem(), None, "round {round}");
    }
    assert!(answers > 250, "{answers}");
}

/// Damage in the streams that everything hangs on.
#[test]
fn damage_in_every_stream_is_survived() {
    let mut seed = 4711u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let own = F.good.sizes(F.module).0;
    let some: Vec<u32> = (0..8).map(|i| F.rva + i * F.at.2 / 8).collect();
    let mut opened = 0;
    for _ in 0..100 {
        let mut m = F.good.clone();
        let s = [2usize, 3, 3, 4, own, own][next(6) as usize];
        for _ in 0..1 + next(12) {
            let n = m.0[s].len() as u64;
            let at = if next(3) == 0 { next(n.min(200) - 4) } else { next(n - 4) } as usize;
            let v = [0u32, 0xFFFF_FFFF, 0x7FFF_FFFF, 0xFFFF, 60_000, next(1 << 32) as u32][next(6) as usize].to_le_bytes();
            let len = [1, 2, 4][next(3) as usize];
            m.0[s][at..at + len].copy_from_slice(&v[..len]);
        }
        if let Ok(l) = F.open("streams", &m) {
            ask(&l, &some);
            opened += 1;
        }
    }
    assert!(opened > 50, "{opened}");
}

fn text(name: &str, all: String) -> Text {
    Text::new(name, From::File { path: name.into(), changed: false }, all)
}

#[test]
fn odd_texts_are_quick() {
    soon("200000 raw strings without an end", Duration::from_millis(300), || text("a.cpp", "R\"a\" ".repeat(200_000)));

    // One line of a program that writes programs. Only its start is shown, cut between characters.
    let t = text("a.cpp", format!("{}\nint b;\n", "\u{e9}x=1;".repeat(1 << 20)));
    soon("a screen with a line of 6 MB", Duration::from_millis(20), || (t.inks(1).len(), t.name(1, 100)));
    assert!(t.is_cut(1) && !t.is_cut(2) && t.line(1).len() <= 4096 && t.line(2) == "int b;");
    assert!(t.inks(1).iter().all(|(r, _)| t.line(1).get(r.clone()).is_some()));

    assert!(Text::decode(&vec![b'\n'; 5_000_000]).is_err());
}

/// Structures in structures, in the file that the PDB names for a type.
#[test]
fn a_source_with_deep_structures_is_quick() {
    let (types, lines) = (&F.b.types, &F.b.lines);
    let (file, line) = lines.definition("Point").unwrap();
    let mut elsewhere = F.good.clone();
    for s in &mut elsewhere.0 {
        let at: Vec<usize> = memchr::memmem::find_iter(&s.to_ascii_lowercase(), b"\\fixtures\\source").collect();
        at.into_iter().for_each(|i| s[i + 8] = b'z');
    }
    let l = F.open("elsewhere", &elsewhere).unwrap();
    let dir = F.b.path.with_file_name("deep");
    fs::create_dir_all(&dir).unwrap();
    let copy = dir.join(Path::new(&lines.files()[file as usize]).file_name().unwrap());
    fs::write(&copy, format!("{}struct Point {{ int x;{}{}}};\n", "\n".repeat(line as usize - 1), "struct{int q;".repeat(4000), "}a;".repeat(4000))).unwrap();
    let mut roots = Roots::default();
    roots.learn(&l.files()[file as usize], &copy);
    let d = soon("4000 structures in each other", Duration::from_millis(400), || definition(types, "Point", "", Some(&l), &roots, &Headers::default())).unwrap();
    assert!(matches!(d.text.from, From::File { changed: true, .. }), "{:?}", d.text.from);
    fs::remove_dir_all(dir).unwrap();
}

/// Memory is only told apart in a program that does nothing else.
#[test]
fn memory_stays_small() {
    LazyLock::force(&F);
    let out = Command::new(std::env::current_exe().unwrap()).args(["hostile::memory_alone", "--exact", "--ignored", "--nocapture"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    println!("{said}");
    assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
#[ignore = "started by memory_stays_small"]
fn memory_alone() {
    let show = |what: &str, kept: usize, peak: usize, limits: (usize, usize)| {
        println!("{what}: keeps {kept} MB, at most {peak} MB");
        assert!(kept <= limits.0 && peak <= limits.1, "{what}: keeps {kept} MB, at most {peak} MB");
    };
    let l = F.open("shared", &F.shared()).unwrap();
    let (_, kept, peak) = memory(|| l.coded(0));
    show("one stream for many modules", kept, peak, (10, 60));

    let code = F.b.image.sections.iter().find(|s| s.name == ".text").unwrap().vsize as u32 - 16;
    let mut m = F.good.clone();
    m.set(F.module, &[F.proc_at("mine", 0, 0, code), END.to_vec()].concat().repeat(40), &[F.sums().0, F.rows(0, code, &[(0, 7)])].concat());
    let l = F.open("all", &m).unwrap();
    let (_, kept, peak) = memory(|| (l.coded(F.file), l.of(F.file, 7)));
    show("forty functions that are all of the code", kept, peak, (30, 60));

    // Four thousand functions of a namespace with a name of 60000 letters.
    let mut m = F.good.clone();
    let ipi = &mut m.0[4];
    let (mut at, mut first) = (u32_at(ipi, 4), u32_at(ipi, 8) as u32);
    while at < ipi.len() {
        at += u16_at(ipi, at) + 2;
        first += 1;
    }
    ipi.extend(record(0x1605, &[&words(&[0])[..], &vec![b'n'; 60_000], &[0]].concat()));
    let (mut symbols, mut inlinees) = (F.proc("mine", 0), words(&[0]));
    for i in 1..=4000 {
        ipi.extend(record(0x1601, &[&words(&[first, 0])[..], b"f\0"].concat()));
        symbols.extend(record(0x114D, &[&words(&[0, 0, first + i])[..], &[3, 0, 4, 16]].concat()));
        symbols.extend(record(0x114E, &[]));
        inlinees.extend(words(&[first + i, F.sums().1, 5]));
    }
    symbols.extend(END);
    m.set(F.module, &symbols, &[F.sums().0, F.line(), piece(0xF6, inlinees)].concat());
    let l = F.open("space", &m).unwrap();
    let (at, kept, peak) = memory(|| l.at(F.rva).unwrap());
    assert!(at.levels[0].function.len() < 200, "{}", at.levels[0].function.len());
    show("a namespace with a long name", kept, peak, (10, 60));

    // A list of arguments that says it is longer than its record.
    let mut m = F.good.clone();
    let tpi = &mut m.0[2];
    let mut at = u32_at(tpi, 4);
    while u16_at(tpi, at + 2) != 0x1201 {
        at += u16_at(tpi, at) + 2;
    }
    put32(tpi, at + 4, 200 << 20);
    let l = F.open("list", &m).unwrap();
    let (_, kept, peak) = memory(|| l.variables(F.rva + 20));
    assert!(l.at(F.rva).is_some());
    show("an endless list of arguments", kept, peak, (40, 100));

    // No damage, but a program with a PDB of a quarter of a gigabyte: this one.
    let l = open(&std::env::current_exe().unwrap()).2;
    let t = Instant::now();
    let (starts, kept, peak) = memory(|| l.starts(&Token::default()));
    println!("{} functions in {:?}", starts.len(), t.elapsed());
    show("the first lines of all functions", kept, peak, (30, 400));
    let t = Instant::now();
    let (_, kept, peak) = memory(|| starts.iter().step_by(100).for_each(|s| drop(l.at(s.code.start))));
    println!("a hundredth of them in {:?}", t.elapsed());
    show("modules everywhere", kept, peak, (120, 400));
    let l = open(&std::env::current_exe().unwrap()).2;
    let file = l.files().iter().position(|f| f.ends_with(r"core\src\ptr\mod.rs")).unwrap() as FileId;
    let t = Instant::now();
    let (_, kept, peak) = memory(|| l.coded(file));
    println!("lines of a file that all modules use in {:?}", t.elapsed());
    show("a file that all modules use", kept, peak, (100, 600));

    let t = text("a.cpp", "x=1;".repeat(8 << 20));
    let (_, kept, peak) = memory(|| t.inks(1));
    show("a line of 32 MB", kept, peak, (1, 5));
}
