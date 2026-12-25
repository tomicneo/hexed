//! Engine and rendering benchmarks. Times are the minimum of several runs.
//!
//! `cargo run --release --example bench [filter]` runs the cases whose `group/name`
//! contains the filter. `profile/` cases time parts of the others, to show where time goes.
use eframe::egui::{self, Id, Rect, Shape, epaint::{Primitive, TextShape}, pos2, vec2};
use hexed::{
    core::{
        buffer::{Buffer, Snapshot},
        jobs::{Job, Poll, Token},
        search::{self, Match, Mode, Pattern},
        stats,
    },
    re::{
        image::{self, Image, SymbolKind},
        scan, strings, xref,
    },
    ui::{
        doc::{Doc, Pane},
        look::Look,
        hexview, minimap, theme,
    },
};
use rayon::prelude::*;
use std::{
    cell::LazyCell,
    hint::black_box,
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

const MB: usize = 1 << 20;
/// Edit cases stop here and project the rest, as if the cost of an edit grew with their number.
const CAP: Duration = Duration::from_millis(2500);

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

enum Work {
    Bytes(usize),
    Ops(usize),
}

struct Bench {
    filter: String,
}

impl Bench {
    fn wants(&self, name: &str) -> bool {
        name.contains(&self.filter)
    }

    fn line(&self, name: &str, t: Duration, work: Work, note: &str) {
        let s = t.as_secs_f64();
        let time = match s {
            s if s < 1e-3 => format!("{:.2} us", s * 1e6),
            s if s < 1.0 => format!("{:.2} ms", s * 1e3),
            s => format!("{s:.2} s"),
        };
        let rate = match work {
            Work::Bytes(n) => format!("{:.2} GB/s", n as f64 / s / 1e9),
            Work::Ops(n) => format!("{:.1} ns/op", s * 1e9 / n as f64),
        };
        println!("{name:<54}{time:>12}{rate:>18}   {note}");
    }

    /// `prepare` is untimed. The result is dropped untimed too, after `count` has read it.
    fn run<S, R>(&self, name: &str, runs: usize, work: Work, mut prepare: impl FnMut() -> S, mut f: impl FnMut(&mut S) -> R, count: impl Fn(&R) -> usize) {
        if !self.wants(name) {
            return;
        }
        let (mut best, mut n) = (Duration::MAX, 0);
        for _ in 0..runs {
            let mut state = prepare();
            let t = Instant::now();
            let r = black_box(f(&mut state));
            best = best.min(t.elapsed());
            n = count(&r);
        }
        self.line(name, best, work, &if n > 0 { format!("{n} results") } else { String::new() });
    }

    /// How long `work` goes on after its job is dropped: the worst of 20 tries.
    fn cancel(&self, name: &str, snap: &Snapshot, work: impl Fn(&Snapshot, &Token) + Clone + Send + 'static) {
        if !self.wants(name) {
            return;
        }
        let (mut worst, mut late) = (Duration::ZERO, 0);
        for i in 0..20 {
            let (tx, rx) = std::sync::mpsc::channel();
            let (snap, work) = (snap.clone(), work.clone());
            let job = Job::spawn(|| (), move |t| {
                work(&snap, t);
                tx.send((Instant::now(), t.cancelled())).unwrap();
            });
            std::thread::sleep(Duration::from_micros(200 * i));
            let t = Instant::now();
            drop(job);
            let (end, cancelled) = rx.recv().unwrap();
            if cancelled {
                worst = worst.max(end.saturating_duration_since(t));
                late += 1;
            }
        }
        self.line(name, worst, Work::Ops(1), &format!("worst of {late}"));
    }

    /// Time `ops` calls of `f`, giving up after `cap`.
    fn capped(&self, name: &str, ops: usize, cap: Duration, mut f: impl FnMut(usize)) -> usize {
        let t = Instant::now();
        let mut done = 0;
        while done < ops && (done % 64 != 0 || t.elapsed() < cap) {
            f(done);
            done += 1;
        }
        let e = t.elapsed();
        let note = if done < ops {
            format!("stopped after {done} of {ops}; all would take ~{:.0} s", e.as_secs_f64() * (ops as f64 / done as f64).powi(2))
        } else {
            format!("{done} edits")
        };
        if self.wants(name) {
            self.line(name, e, Work::Ops(done), &note);
        }
        done
    }
}

/// `n` pieces: every `gap` bytes, four are replaced.
fn fragmented(data: Vec<u8>, n: usize, gap: u64) -> Buffer {
    let mut b = Buffer::from_vec(data);
    let starts: Vec<u64> = (0..n as u64 / 2).map(|i| i * gap + 1).collect();
    b.replace_many(&starts, 4, b"\xAA\xBB\xCC\xDD");
    b
}

fn buffer(b: &Bench) {
    let (over, undo) = ("buffer/overwrite 200k random", "buffer/undo all overwrites");
    if b.wants(over) || b.wants(undo) {
        let mut rng = Rng(1);
        let mut buf = Buffer::from_vec(vec![0x55; 64 * MB]);
        let done = b.capped(over, 200_000, CAP, |_| buf.overwrite(rng.below(64 * MB) as u64, &[1], false));
        b.capped(undo, done, Duration::MAX, |_| drop(buf.undo()));
    }
    let (ins, undo) = ("buffer/insert+delete 20k random", "buffer/undo all inserts+deletes");
    if b.wants(ins) || b.wants(undo) {
        let mut rng = Rng(2);
        let mut buf = Buffer::from_vec(vec![0x55; 64 * MB]);
        let done = b.capped(ins, 20_000, CAP, |i| {
            let at = rng.below(63 * MB) as u64;
            if i % 2 == 0 { buf.insert(at, b"abc", false) } else { buf.delete(at..at + 5) }
        });
        b.capped(undo, done, Duration::MAX, |_| drop(buf.undo()));
    }

    let hits: Vec<u64> = (0..200_000).map(|i| i * 300 + 7).collect();
    let fresh = || Buffer::from_vec(vec![0x55; 64 * MB]);
    b.run("buffer/replace_many 200k hits", 4, Work::Ops(200_000), fresh, |d| d.replace_many(&hits, 4, b"wxyz"), |_| 0);
    let replaced = || {
        let mut d = fresh();
        d.replace_many(&hits, 4, b"wxyz");
        d
    };
    b.run("buffer/undo replace_many 200k", 4, Work::Ops(200_000), replaced, |d| d.undo(), |_| 0);
    // Typing: each byte lands right after the last one.
    b.run("buffer/overwrite 50k sequential", 3, Work::Ops(50_000), fresh, |d| (0..50_000).for_each(|i| d.overwrite(i, &[i as u8], false)), |_| 0);
    b.run("buffer/overwrite at 600k pieces", 4, Work::Ops(100), || fragmented(vec![0; 16 * MB], 600_000, 50), |d| (0..100).for_each(|i| d.overwrite(i * 9973 * 16, &[1], false)), |_| 0);
    b.run("buffer/insert at 600k pieces", 4, Work::Ops(100), || fragmented(vec![0; 16 * MB], 600_000, 50), |d| (0..100).for_each(|i| d.insert(i * 9973 * 16, &[1], false)), |_| 0);
    b.run("buffer/delete all and undo, 600k pieces", 4, Work::Ops(1), || fragmented(vec![0; 16 * MB], 600_000, 50), |d| {
        d.delete(0..d.len());
        d.undo()
    }, |_| 0);
    b.run("buffer/patches, 50k of 4 bytes", 4, Work::Ops(50_000), || fragmented(vec![0x55; 16 * MB], 100_000, 320), |d| d.view().patches(usize::MAX), Vec::len);
    b.run("buffer/overwrite at 100k pieces", 4, Work::Ops(100), || fragmented(vec![0; 16 * MB], 100_000, 320), |d| (0..100).for_each(|i| d.overwrite(i * 9973 * 16, &[1], false)), |_| 0);

    let frag = LazyCell::new(|| fragmented(vec![0x55; 16 * MB], 100_000, 320).snapshot());
    let at: Vec<u64> = {
        let mut rng = Rng(3);
        (0..1_000_000).map(|_| rng.below(16 * MB - 1024) as u64).collect()
    };
    let snap = || frag.clone();
    b.run("buffer/byte() random, 100k pieces", 5, Work::Ops(at.len()), snap, |s| at.iter().map(|&p| s.byte(p).unwrap() as usize).sum::<usize>(), |_| 0);
    b.run("buffer/byte() sequential, 100k pieces", 5, Work::Ops(at.len()), snap, |s| (0..at.len() as u64).map(|p| s.byte(p).unwrap() as usize).sum::<usize>(), |_| 0);
    let few = &at[..100_000];
    b.run("buffer/slice(1 KB) random, 100k pieces", 5, Work::Ops(few.len()), snap, |s| few.iter().map(|&p| s.slice(p..p + 1024).len()).sum::<usize>(), |_| 0);
    b.run("buffer/patched_mask(1 KB), 100k pieces", 5, Work::Ops(few.len()), snap, |s| few.iter().map(|&p| s.patched_mask(p..p + 1024).len()).sum::<usize>(), |_| 0);
    b.run("buffer/slice all 16 MB, 100k pieces", 5, Work::Bytes(16 * MB), snap, |s| s.all().len(), |_| 0);
    b.run("buffer/snapshot clone", 5, Work::Ops(100_000), snap, |s| (0..100_000).for_each(|_| drop(black_box(s.clone()))), |_| 0);

    for (name, add, pieces, hold) in [
        ("buffer/edit, snapshot held, 64 MB added", 64 * MB, 0, true),
        ("buffer/edit, snapshot held, 60 KB added", 60 << 10, 0, true),
        ("buffer/edit, snapshot held, 100k pieces", 0, 100_000, true),
        ("buffer/edit, snapshot held, 600k pieces", 0, 600_000, true),
        ("buffer/edit, none held, 64 MB added", 64 * MB, 0, false),
    ] {
        if !b.wants(name) {
            continue;
        }
        let mut buf = fragmented(vec![0; 16 * MB], pieces, if pieces > 100_000 { 50 } else { 320 });
        if add > 0 {
            buf.insert(0, &vec![7; add], false);
        }
        let mut best = Duration::MAX;
        for i in 0..12 {
            let held = hold.then(|| buf.snapshot());
            let t = Instant::now();
            buf.overwrite(1000 + i * 2, &[1], false);
            best = best.min(t.elapsed());
            drop(held);
        }
        b.line(name, best, Work::Ops(1), "");
    }

    b.run("buffer/job spawn, on the calling thread", 200, Work::Ops(1), || (), |_| Job::spawn(|| (), |_| 1), |_| 0);
    b.run("buffer/job spawn to result", 200, Work::Ops(1), || (), |_| {
        let job = Job::spawn(|| (), |_| 1);
        while !matches!(job.poll(), Poll::Ready(_)) {
            std::hint::spin_loop();
        }
    }, |_| 0);
}

const WORDS: &[&str] = &["Kernel32", "error", "file", "The", "handle", "invalid", "%s: %d\n", "Software\\Microsoft", "create", "window", "0x%08x", "version", "of", "to", "failed"];

/// 64 KB regions of x64-like code (half), text and zeroes (a quarter each).
fn synthetic(len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    v.par_chunks_mut(64 << 10).enumerate().for_each(|(i, out)| {
        let mut rng = Rng(0x9E3779B97F4A7C15 ^ ((i as u64 + 1) * 0x1234567));
        let mut at = 0;
        let kind = rng.below(4);
        while kind != 0 && at < out.len() {
            let mut put = |b: &[u8]| {
                let n = b.len().min(out.len() - at);
                out[at..at + n].copy_from_slice(&b[..n]);
                at += n;
            };
            if kind == 1 {
                put(WORDS[rng.below(WORDS.len())].as_bytes());
                put(if rng.below(6) == 0 { b"\0" } else { b" " });
                continue;
            }
            // Relative operands are mostly small, so their high bytes are 00 or FF.
            let r = rng.next().to_le_bytes();
            let hi = if r[7] & 1 == 0 { 0 } else { 0xFF };
            match rng.below(14) {
                0 => put(&[0x48, 0x89, 0x5C, 0x24, r[0] & 0x78]),
                1 | 2 => put(&[0x48, 0x8B, r[0]]),
                3 => put(&[0x48, 0x8B, 0x44, 0x24, r[0] & 0x78]),
                4 | 5 => put(&[0xE8, r[0], r[1], r[2], hi]),
                6 => put(&[0x48, 0x8D, 0x0D, r[0], r[1], r[2] & 0x1F, 0]),
                7 => put(&[0x0F, 0x84, r[0], r[1] & 3, 0, 0]),
                8 => put(&[0x33, 0xC0]),
                9 => put(&[0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC]),
                10 => put(&[0x48, 0x83, 0xEC, r[0] & 0x78]),
                11 => put(&[0x85, 0xC0, 0x74, r[0]]),
                12 => put(&[0x41, 0xB8, r[0], 0, 0, 0]),
                _ => put(&[0xFF, 0x15, r[0], r[1], r[2] & 0x1F, 0]),
            }
        }
    });
    v
}

fn searching(b: &Bench) {
    let len = 256 * MB;
    let data = LazyCell::new(|| {
        let mut v = synthetic(len);
        let mut rng = Rng(4);
        for needle in [&b"\x48\x8B\x05\xDE\xAD\xBE\xEF\x11"[..], b"\x48\x89\x5C\x24\x08\x57\x48\x83\xEC\x20", b"creAteFILEw", b"https://example.test/", b"\x48\x8B\xCC\x48\x8B"] {
            for _ in 0..1000 {
                let at = rng.below(len - 64);
                v[at..at + needle.len()].copy_from_slice(needle);
            }
        }
        Snapshot::from_vec(v)
    });
    // The most any scan could reach: read every byte once, in parallel.
    b.run("search/(floor) read all 256 MB", 5, Work::Bytes(len), || data.clone(), |s| {
        let all = s.all();
        all.par_chunks(4 * MB).map(|c| c.chunks_exact(8).fold(0u64, |a, w| a ^ u64::from_le_bytes(w.try_into().unwrap()))).reduce(|| 0, |a, b| a ^ b)
    }, |_| 0);
    for (name, mode, query, ignore_case) in [
        ("search/exact 8 byte", Mode::Hex, "48 8B 05 DE AD BE EF 11", false),
        ("search/wildcard prologue", Mode::Hex, "48 89 5C 24 ?? 57 48 83 EC ??", false),
        ("search/nibble wildcard, no fixed byte", Mode::Hex, "4? 8? 5? 2? ?8 5?", false),
        ("search/zeroes x8 (hits limit)", Mode::Hex, "0000000000000000", false),
        ("search/zeroes x256", Mode::Hex, &"00".repeat(256), false),
        ("search/common anchor 48 8B CC 48 8B", Mode::Hex, "48 8B CC 48 8B", false),
        ("search/text exact", Mode::Text, "creAteFILEw", false),
        ("search/text ignoring case", Mode::Text, "CreateFileW", true),
        ("search/wildcard with common bytes", Mode::Hex, "48 8B ?? 24 ?? 48", false),
        ("search/one letter, any case", Mode::Text, "e", true),
        ("search/regex with literal", Mode::Regex, r"https?://[a-z.]+", false),
        ("search/regex without literal", Mode::Regex, r"[0-9a-f]{6}-[0-9a-f]{4}", false),
    ] {
        let p = Pattern::parse(mode, query, ignore_case).unwrap();
        b.run(name, 4, Work::Bytes(len), || data.clone(), |s| search::find_all(s, &p, &Token::default()), Vec::len);
        // In cache and on one core, where memory bandwidth cannot hide the cost of the kernel.
        let alone = format!("profile/one thread: {}", name.trim_start_matches("search/"));
        b.run(&alone, 8, Work::Bytes(4 * MB), || data.slice(0..4 * MB as u64).into_owned(), |hay| {
            let mut n = 0;
            p.find_in(hay, |_, _| {
                n += 1;
                true
            });
            n
        }, |n| *n);
    }
    let p = Pattern::parse(Mode::Hex, "48 8B 05 DE AD BE EF 11", false).unwrap();
    b.run("search/next hit, 1000 in the file", 20, Work::Ops(1), || data.clone(), |s| search::find_next(s, &p, len as u64 / 2, &Token::default()), |m| m.iter().count());
}

/// Whole files of one kind, and how soon work stops when nobody wants it any more.
fn extremes(b: &Bench) {
    let len = 256 * MB;
    let t = Token::default();
    let file = |unit: &'static [u8]| LazyCell::new(move || Snapshot::from_vec(unit.repeat(len / unit.len())));
    let (zero, text, wide, mixed) = (file(b"\0\0"), file(b"ab"), file(b"a\0"), LazyCell::new(|| Snapshot::from_vec(synthetic(len))));
    b.run("extreme/strings, zeroes", 4, Work::Bytes(len), || zero.clone(), |s| strings::extract(s, 5, &t), Vec::len);
    b.run("extreme/strings, one string", 4, Work::Bytes(len), || text.clone(), |s| strings::extract(s, 5, &t), Vec::len);
    b.run("extreme/strings, one wide string", 4, Work::Bytes(len), || wide.clone(), |s| strings::extract(s, 5, &t), Vec::len);
    b.run("extreme/strings, mixed", 4, Work::Bytes(len), || mixed.clone(), |s| strings::extract(s, 5, &t), Vec::len);
    b.run("extreme/scan, zeroes", 4, Work::Bytes(len), || zero.clone(), |s| scan::scan(s, &t), Vec::len);
    b.run("extreme/scan, mixed", 4, Work::Bytes(len), || mixed.clone(), |s| scan::scan(s, &t), Vec::len);
    for (name, mode, query) in [
        ("extreme/search 00 in zeroes", Mode::Hex, "00"),
        ("extreme/search near miss in zeroes", Mode::Hex, "00 00 00 00 ?0 00 00 01"),
        ("extreme/search long near miss in zeroes", Mode::Hex, &format!("{} ?1", "00".repeat(64))),
    ] {
        let p = Pattern::parse(mode, query, false).unwrap();
        b.run(name, 4, Work::Bytes(len), || zero.clone(), |s| search::find_all(s, &p, &t), Vec::len);
    }
    // Edited all over: every chunk a scan reads has to be put together from pieces first.
    let edited = LazyCell::new(|| fragmented(synthetic(64 * MB), 600_000, 200).snapshot());
    for (name, mode, query, ignore_case) in [
        ("extreme/600k pieces, search exact", Mode::Hex, "48 8B 05 DE AD BE EF 11", false),
        ("extreme/600k pieces, search ignoring case", Mode::Text, "CreateFileW", true),
    ] {
        let p = Pattern::parse(mode, query, ignore_case).unwrap();
        b.run(name, 6, Work::Bytes(64 * MB), || edited.clone(), |s| search::find_all(s, &p, &t), Vec::len);
    }
    b.run("extreme/600k pieces, strings", 6, Work::Bytes(64 * MB), || edited.clone(), |s| strings::extract(s, 5, &t), Vec::len);
    b.run("extreme/600k pieces, scan", 6, Work::Bytes(64 * MB), || edited.clone(), |s| scan::scan(s, &t), Vec::len);
    b.run("extreme/600k pieces, overview", 6, Work::Bytes(64 * MB), || edited.clone(), |s| stats::overview(s, 1024, &t), |_| 0);
    if b.wants("extreme/cancel") {
        for (name, mode, query) in [
            ("extreme/cancel exact search", Mode::Hex, "11 22 33 44"),
            ("extreme/cancel slow regex", Mode::Regex, r"([a-z]+ ){40}\x01"),
        ] {
            let p = Pattern::parse(mode, query, false).unwrap();
            b.cancel(name, &mixed, move |s, t| drop(search::find_all(s, &p, t)));
        }
        b.cancel("extreme/cancel strings", &mixed, |s, t| drop(strings::extract(s, 5, t)));
        b.cancel("extreme/cancel one string", &text, |s, t| drop(strings::extract(s, 5, t)));
        b.cancel("extreme/cancel scan", &mixed, |s, t| drop(scan::scan(s, t)));
        b.cancel("extreme/cancel digests", &mixed, |s, t| drop(stats::digests(s, 0..s.len(), t)));
    }
}

/// A large system library, or this executable repeated to 24 MB.
fn real_binary() -> Vec<u8> {
    let found = ["mshtml.dll", "edgehtml.dll", "shell32.dll"].iter().filter_map(|n| std::fs::read(format!("C:/Windows/System32/{n}")).ok());
    found.into_iter().find(|v| v.len() >= 20 * MB).unwrap_or_else(|| {
        let own = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        own.iter().copied().cycle().take(24 * MB).collect()
    })
}

struct Real {
    bytes: Vec<u8>,
    snap: Snapshot,
    image: Arc<Image>,
}

fn analysis(b: &Bench, real: &Real) {
    let len = real.bytes.len();
    let snap = || real.snap.clone();
    let t = Token::default();
    b.run("analysis/overview, 1024 buckets", 8, Work::Bytes(len), snap, |s| stats::overview(s, 1024, &t), |_| 0);
    b.run("analysis/digests", 4, Work::Bytes(len), snap, |s| stats::digests(s, 0..s.len(), &t), |_| 0);
    b.run("analysis/histogram, one thread", 8, Work::Bytes(len), snap, |_| stats::histogram(&real.bytes), |_| 0);
    b.run("analysis/strings, min 5", 5, Work::Bytes(len), snap, |s| strings::extract(s, 5, &t), Vec::len);
    b.run("analysis/scan formats and crypto", 5, Work::Bytes(len), snap, |s| scan::scan(s, &t), Vec::len);
    b.run("analysis/image::parse", 5, Work::Bytes(len), snap, |_| image::parse(&real.bytes), |_| 0);
    let import = real.image.symbols.iter().find(|s| s.kind == SymbolKind::Import && s.va != 0 && s.name.contains("GetLastError"));
    let target = import.map(|s| s.va).or(real.image.entry).unwrap_or(0x1000);
    b.run("analysis/xref::find import", 5, Work::Bytes(len), snap, |s| xref::find(s, &real.image, target, &t), Vec::len);

    // No string is this long, so only the scanning is left.
    b.run("profile/strings: scan without hits", 5, Work::Bytes(len), snap, |s| strings::extract(s, usize::MAX, &t), Vec::len);
    b.run("profile/scan: build automaton", 5, Work::Ops(1), || Snapshot::from_vec(vec![]), |s| scan::scan(s, &t), |_| 0);
    let data_only = || {
        let mut i = (*real.image).clone();
        i.sections.iter_mut().for_each(|s| s.exec = false);
        Arc::new(i)
    };
    b.run("profile/xref: pointers only", 5, Work::Bytes(len), data_only, |i| xref::find(&real.snap, i, target, &t), Vec::len);
    fn hash<D: sha2::Digest>(b: &Bench, name: &str, data: &[u8]) {
        b.run(name, 2, Work::Bytes(data.len()), || (), |_| D::digest(data).len(), |_| 0);
    }
    hash::<md5::Md5>(b, "profile/digests: MD5 alone", &real.bytes);
    hash::<sha1::Sha1>(b, "profile/digests: SHA-1 alone", &real.bytes);
    hash::<sha2::Sha256>(b, "profile/digests: SHA-256 alone", &real.bytes);
    b.run("profile/digests: CRC32 alone", 4, Work::Bytes(len), || (), |_| crc32fast::hash(&real.bytes), |_| 0);
}

#[derive(Default, Clone, Copy)]
struct Frame {
    hex: f64,
    map: f64,
    /// egui's own work in the pass.
    pass: f64,
    tess: f64,
}
impl Frame {
    fn total(&self) -> f64 {
        self.hex + self.map + self.pass + self.tess
    }
}

struct Screen {
    ctx: egui::Context,
    time: f64,
    font_size: f32,
    columns: u16,
    /// A file to compare with, and where it differs.
    against: Option<(Snapshot, Vec<Range<u64>>)>,
}

impl Screen {
    fn new(font_size: f32, columns: u16) -> Self {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        Self { ctx, time: 0.0, font_size, columns, against: None }
    }

    fn pass(&mut self, f: impl FnMut(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 1000.0))), time: Some(self.time), focused: true, ..Default::default() };
        let mut out = self.ctx.run_ui(input, f);
        let shapes = std::mem::take(&mut out.shapes);
        out.drop_without_applying_deltas();
        shapes
    }

    fn frame(&mut self, doc: &mut Doc) -> (Frame, Vec<egui::epaint::ClippedShape>) {
        let (mut hex, mut map) = (0.0, 0.0);
        let o = hexview::Opts { font_size: self.font_size, colors: theme::ByteColors::Class, columns: self.columns, show_va: false, structures: None, against: None, id: Id::unique("hex") };
        let start = Instant::now();
        let against = self.against.take();
        let shapes = self.pass(|ui| {
            ui.ctx().memory_mut(|m| m.request_focus(o.id));
            let split = 1600.0 - minimap::WIDTH;
            let t = Instant::now();
            hexview::show(ui, Rect::from_min_max(pos2(0.0, 0.0), pos2(split, 1000.0)), doc, &Look::empty(), &hexview::Opts { against: against.as_ref().map(|a| &a.0), ..o }, &mut vec![]);
            hex += t.elapsed().as_secs_f64();
            let t = Instant::now();
            minimap::show(ui, Rect::from_min_max(pos2(split, 0.0), pos2(1600.0, 1000.0)), doc, &Look::empty(), against.as_ref().map(|a| &*a.1));
            map += t.elapsed().as_secs_f64();
        });
        let pass = start.elapsed().as_secs_f64() - hex - map;
        self.against = against;
        (Frame { hex, map, pass, tess: 0.0 }, shapes)
    }

    fn tessellate(&self, shapes: Vec<egui::epaint::ClippedShape>) -> (f64, usize) {
        let t = Instant::now();
        let out = self.ctx.tessellate(shapes, 1.0);
        let s = t.elapsed().as_secs_f64();
        let vertices = out.iter().map(|p| if let Primitive::Mesh(m) = &p.primitive { m.vertices.len() } else { 0 }).sum();
        (s, vertices)
    }
}

fn rendering(b: &Bench, real: &Real) {
    let open = |buffer: Buffer| {
        let mut d = Doc::new(1, buffer, 0.0);
        d.image = Some(real.image.clone());
        d.overview = stats::overview(d.buffer.view(), 1024, &Token::default());
        let code = real.image.sections.iter().find(|s| s.exec).map_or(0, |s| s.offset);
        d.view.cursor = code + 0x10000;
        d
    };
    let plain = || open(Buffer::from_vec(real.bytes.clone()));
    let selected = || {
        let mut d = plain();
        (d.view.anchor, d.view.cursor, d.view.pane) = (Some(0), d.len() - 1, Pane::Hex);
        d
    };
    let matches = || {
        let mut d = plain();
        let at = d.view.cursor - 4096;
        d.search.matches = Arc::new((0..1_000_000).map(|i| Match { start: at + i * 4, len: 2 }).collect());
        d
    };
    let pieces = || {
        let mut d = open(fragmented(real.bytes.clone(), 100_000, 16));
        d.view.cursor = 0x40000;
        d
    };
    // Single-byte hits that never touch, the most there can be on screen.
    let bytes = || {
        let mut d = plain();
        let at = d.view.cursor - 8192;
        d.search.matches = Arc::new((0..1_000_000).map(|i| Match { start: at + i * 2, len: 1 }).collect());
        d
    };
    // Hits all over the file, so the map is full of ticks.
    let spread = || {
        let mut d = plain();
        d.search.matches = Arc::new((0..1_000_000).map(|i| Match { start: i * 24, len: 2 }).collect());
        d
    };
    type Make<'a> = &'a dyn Fn() -> Doc;
    let cases: [(&str, Make, f32, u16, bool); 12] = [
        ("render/idle", &plain, 13.5, 16, false),
        ("render/scrolling", &plain, 13.5, 16, true),
        ("render/large selection", &selected, 13.5, 16, false),
        ("render/1M matches", &matches, 13.5, 16, false),
        ("render/1M matches over the whole file", &spread, 13.5, 16, false),
        ("render/100k pieces", &pieces, 13.5, 16, false),
        ("render/64 columns", &plain, 8.5, 64, false),
        ("render/64 columns scrolling", &plain, 8.5, 64, true),
        ("render/64 columns selection", &selected, 8.5, 64, false),
        ("render/comparing, 12M differences", &plain, 13.5, 16, false),
        ("render/every other byte matches", &bytes, 13.5, 16, false),
        ("render/64 columns every other byte matches", &bytes, 8.5, 64, false),
    ];
    if cases.iter().any(|c| b.wants(c.0)) {
        println!("{:<38}{:>9}{:>9}{:>9}{:>9}{:>9}   us per frame", "", "hexview", "minimap", "egui", "tessel.", "total");
    }
    for (name, make, font, columns, scrolling) in cases {
        if !b.wants(name) {
            continue;
        }
        let mut doc = make();
        let mut screen = Screen::new(font, columns);
        if name.contains("comparing") {
            let other = real.bytes.iter().enumerate().map(|(i, b)| b ^ (i & 1) as u8).collect();
            screen.against = Some((Snapshot::from_vec(other), (0..real.bytes.len() as u64 / 2).map(|i| i * 2 + 1..i * 2 + 2).collect()));
        }
        let top = real.image.sections.iter().find(|s| s.exec).map_or(0, |s| s.offset) + 0x10000;
        let top = (if name.contains("pieces") { 0x40000 } else { top } / columns as u64 - 20) as f64;
        (doc.view.cols, doc.view.scroll, doc.view.target) = (columns as u64, top, top);
        // Let the fade-in animations end first.
        for _ in 0..60 {
            let (_, shapes) = screen.frame(&mut doc);
            screen.tessellate(shapes);
        }
        assert_eq!(doc.view.cols, columns as u64, "{name}: the columns do not fit");
        const FRAMES: usize = 40;
        let (mut best, mut size) = (Frame { hex: f64::MAX, ..Default::default() }, (0, 0));
        for _ in 0..10 {
            let mut sum = Frame::default();
            if scrolling {
                (doc.view.scroll, doc.view.target) = (top, top);
            }
            for _ in 0..FRAMES {
                if scrolling {
                    doc.view.target += 1.73;
                    doc.view.scroll = doc.view.target;
                }
                let (f, shapes) = screen.frame(&mut doc);
                let count = shapes.len();
                let (tess, vertices) = screen.tessellate(shapes);
                size = (count, vertices);
                sum = Frame { hex: sum.hex + f.hex, map: sum.map + f.map, pass: sum.pass + f.pass, tess: sum.tess + tess };
            }
            if sum.total() < best.total() {
                best = sum;
            }
        }
        let us = |s: f64| s * 1e6 / FRAMES as f64;
        println!(
            "{name:<38}{:>9.0}{:>9.0}{:>9.0}{:>9.0}{:>9.0}   {} shapes, {} vertices",
            us(best.hex), us(best.map), us(best.pass), us(best.tess), us(best.total()), size.0, size.1
        );
    }

    let parts = ["profile/tessellate text only", "profile/tessellate the rest", "profile/ui: 512 cached glyph layouts", "profile/ui: push 1600 text shapes", "profile/ui: push 8200 text shapes", "profile/ui: 60 gutter labels"];
    if !parts.iter().any(|p| b.wants(p)) {
        return;
    }
    let mut doc = plain();
    let mut screen = Screen::new(13.5, 16);
    let top = (doc.view.cursor / 16 - 20) as f64;
    (doc.view.scroll, doc.view.target) = (top, top);
    let shapes = (0..60).map(|_| screen.frame(&mut doc).1).last().unwrap();
    let (text, rest): (Vec<_>, Vec<_>) = shapes.into_iter().partition(|s| matches!(s.shape, Shape::Text(_)));
    for (name, part) in [(parts[0], text), (parts[1], rest)] {
        let n = part.len();
        b.run(name, 200, Work::Ops(n), || part.clone(), |p| screen.tessellate(std::mem::take(p)).1, |_| 0);
    }
    // What the grid does per frame, in isolation.
    let mut inside = |name: &str, ops: usize, f: &dyn Fn(&egui::Painter)| {
        if !b.wants(name) {
            return;
        }
        let mut best = Duration::MAX;
        for _ in 0..100 {
            screen.pass(|ui| {
                let p = ui.painter().clone();
                let t = Instant::now();
                f(&p);
                best = best.min(t.elapsed());
            });
        }
        b.line(name, best, Work::Ops(ops), "");
    };
    let font = theme::mono(13.5);
    let layout = |p: &egui::Painter, s: String| p.layout_no_wrap(s, font.clone(), egui::Color32::PLACEHOLDER);
    inside(parts[2], 512, &|p| {
        for i in 0..=255u8 {
            black_box(layout(p, format!("{i:02X}")));
            black_box(layout(p, hexed::core::export::printable(i).to_string()));
        }
    });
    for (name, n) in [(parts[3], 1600), (parts[4], 8200)] {
        inside(name, n, &|p| {
            let g = layout(p, "00".into());
            let shapes: Vec<Shape> = (0..n).map(|i| Shape::Text(TextShape::new(pos2(i as f32, 9.0), g.clone(), theme::TEXT()))).collect();
            p.extend(shapes);
        });
    }
    inside(parts[5], 60, &|p| {
        for i in 0..60 {
            p.text(pos2(0.0, i as f32 * 16.0), egui::Align2::LEFT_CENTER, format!("{:08X}", i * 16), font.clone(), theme::TEXT());
        }
    });
}

fn main() {
    let start = Instant::now();
    let b = Bench { filter: std::env::args().nth(1).unwrap_or_default() };
    let bytes = real_binary();
    let image = Arc::new(image::parse(&bytes).expect("a known executable format"));
    let real = Real { snap: Snapshot::from_vec(bytes.clone()), image, bytes };
    buffer(&b);
    searching(&b);
    extremes(&b);
    analysis(&b, &real);
    rendering(&b, &real);
    println!("finished in {:.1} s", start.elapsed().as_secs_f64());
}
