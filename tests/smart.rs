//! Runs the realtime heuristics over real binaries, the way a cursor would.
//!
//! `cargo test --release --test smart -- --ignored --nocapture` prints the full report.
//! `SMART_POSITIONS`, `SMART_FILES` (separated by `;`), `SMART_SHOW` (outputs to print per
//! file), `SMART_ONLY` (part of a detector id), `SMART_RAW=1` (ignore the header) and `SMART_SEED`
//! adjust it.
use hexed::{
    core::{
        buffer::{Buffer, Snapshot},
        jobs::{Job, Token},
    },
    re::{
        image::{self, Arch, Image},
        smart::{self, FileModel, Insight},
    },
};
use std::{
    collections::BTreeMap,
    ops::Range,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

const FILES: &str = "C:/Windows/System32/notepad.exe;C:/Windows/System32/kernel32.dll;C:/Windows/System32/ntdll.dll;C:/Windows/System32/user32.dll;C:/Windows/System32/crypt32.dll;C:/Windows/System32/combase.dll;C:/Windows/System32/ntoskrnl.exe;C:/Windows/System32/drivers/tcpip.sys;C:/Windows/System32/mscoree.dll;C:/Windows/System32/locale.nls;C:/Windows/System32/stdole2.tlb;C:/Windows/SysWOW64/kernel32.dll;C:/Windows/SysWOW64/shell32.dll;C:/Windows/Microsoft.NET/Framework64/v4.0.30319/System.dll;C:/Windows/Fonts/arial.ttf";

/// xorshift64*, so that a run can be repeated.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1)
    }
}

struct File {
    name: String,
    snap: Snapshot,
    image: Option<Arc<Image>>,
    model: FileModel,
    took: Duration,
}

impl File {
    fn new(name: &str, data: Vec<u8>) -> Self {
        let image = image::parse(&data).map(Arc::new);
        Self::with(name, data, image)
    }

    fn with(name: &str, data: Vec<u8>, image: Option<Arc<Image>>) -> Self {
        let snap = Buffer::from_vec(data).snapshot();
        let start = Instant::now();
        let model = smart::model(&snap, image.as_ref(), &Token::default());
        Self { name: name.into(), took: start.elapsed(), snap, image, model }
    }

    fn open(path: &str) -> Option<Self> {
        Some(Self::new(Path::new(path).file_name()?.to_str()?, std::fs::read(path).ok()?))
    }

    fn live(&self, cursor: u64, selection: Option<Range<u64>>, surveyed: bool) -> Vec<Insight> {
        smart::live(&smart::Input {
            snap: &self.snap,
            image: self.image.as_ref(),
            model: surveyed.then_some(&self.model),
            cursor,
            selection,
            little_endian: true,
            arch: self.image.as_ref().map_or(Arch::X64, |i| i.arch),
            known: None,
        })
    }

    /// Half the positions anywhere, half in a random section, so that small sections count.
    fn position(&self, rng: &mut Rng) -> u64 {
        let sections = self.image.as_ref().map_or(&[][..], |i| &i.sections);
        if rng.below(2) == 0 && !sections.is_empty() {
            let s = &sections[rng.below(sections.len() as u64) as usize];
            if s.size > 0 {
                return s.offset + rng.below(s.size);
            }
        }
        rng.below(self.snap.len())
    }
}

#[derive(Default)]
struct Tally {
    /// Answers that took over 1 ms at the first attempt. `times` holds the best of five for these.
    slow: usize,
    times: Vec<Duration>,
    answered: usize,
    ids: BTreeMap<&'static str, usize>,
}

impl Tally {
    /// One timed cursor move.
    fn ask(&mut self, f: &File, cursor: u64, selection: Option<Range<u64>>, surveyed: bool) -> Vec<Insight> {
        let start = Instant::now();
        let out = f.live(cursor, selection.clone(), surveyed);
        let mut took = start.elapsed();
        // A slow answer may only have been interrupted; a slow detector is slow every time.
        if took > Duration::from_millis(1) {
            self.slow += 1;
            for _ in 0..4 {
                let start = Instant::now();
                f.live(cursor, selection.clone(), surveyed);
                took = took.min(start.elapsed());
            }
        }
        self.times.push(took);
        self.answered += !out.is_empty() as usize;
        for i in &out {
            *self.ids.entry(i.id).or_default() += 1;
        }
        check(f, &out, cursor, selection);
        out
    }

    fn percentile(&mut self, p: f64) -> Duration {
        self.times.sort_unstable();
        self.times.get(((self.times.len() as f64 * p) as usize).min(self.times.len().saturating_sub(1))).copied().unwrap_or_default()
    }

    fn line(&mut self) -> String {
        let t = [0.5, 0.95, 0.99, 0.999, 1.0].map(|p| self.percentile(p).as_micros());
        format!("{:>6} positions, {:>3}% answered, us p50 {} p95 {} p99 {} p99.9 {} max {}, first try over 1 ms: {}", self.times.len(), self.answered * 100 / self.times.len().max(1), t[0], t[1], t[2], t[3], t[4], self.slow)
    }
}

/// What must hold for every answer.
fn check(f: &File, out: &[Insight], cursor: u64, selection: Option<Range<u64>>) {
    let at = || format!("{} at {cursor:X}, selection {selection:X?}: {out:#?}", f.name);
    assert!(out.len() <= 4, "too many: {}", at());
    for i in out {
        assert!((0.0..=1.0).contains(&i.confidence), "confidence: {}", at());
        assert!(!i.title.is_empty() && i.title.chars().count() <= 72 && !i.title.contains('\n'), "title: {}", at());
        assert!(!i.detail.is_empty() && !i.detail.contains('\n'), "detail: {}", at());
        assert!(i.range.as_ref().is_none_or(|r| r.start < r.end && r.end <= f.snap.len()), "range: {}", at());
        match &i.action {
            Some((_, smart::Suggestion::Goto(o))) => assert!(*o < f.snap.len(), "goto: {}", at()),
            Some((_, smart::Suggestion::Select(r) | smart::Suggestion::Decode { range: r, .. })) => assert!(r.start < r.end && r.end <= f.snap.len(), "action range: {}", at()),
            _ => {}
        }
    }
    let code = out.iter().any(|i| i.id.starts_with("code."));
    let table = out.iter().any(|i| matches!(i.id, "layout.records" | "layout.floats" | "layout.ascending"));
    assert!(!(code && table), "contradiction: {}", at());
}

fn var<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// The report to read before changing a threshold.
#[test]
#[ignore = "a report, not a test"]
fn survey() {
    let (n, show, only) = (var("SMART_POSITIONS", 20_000usize), var("SMART_SHOW", 6usize), var("SMART_ONLY", String::new()));
    let mut rng = Rng(var("SMART_SEED", 0x9E37_79B9_7F4A_7C15u64) | 1);
    let mut total = Tally::default();
    for path in var("SMART_FILES", FILES.to_string()).split(';') {
        let Some(mut f) = File::open(path) else { continue };
        if var("SMART_RAW", 0) == 1 {
            f = File::with(&f.name, f.snap.all().into_owned(), None);
        }
        let mut tally = Tally::default();
        let mut shown: Vec<String> = vec![];
        for k in 0..n {
            let cursor = f.position(&mut rng);
            let selection = (k % 10 == 0).then(|| cursor..(cursor + 4 + rng.below(200)).min(f.snap.len())).filter(|s| s.start < s.end);
            let out = tally.ask(&f, cursor, selection.clone(), true);
            // A uniform sample of the answers, by reservoir.
            if out.iter().any(|i| i.id.contains(&only)) {
                let place = f.model.region_at(cursor).map_or(String::new(), |r| format!("{} {}", r.kind.label(), r.label));
                let section = f.image.as_ref().and_then(|i| i.section_at(cursor)).map_or("", |s| &s.name);
                let mut text = format!("  {cursor:08X} {section} [{place}]{}", selection.map_or(String::new(), |s| format!(" selected {}", s.end - s.start)));
                for i in &out {
                    let button = i.action.as_ref().map_or("-", |a| &a.0);
                    text += &format!("\n      {:.2} {:<17} {} | {} | <{button}>", i.confidence, i.id, i.title, i.detail);
                }
                let slot = rng.below(k as u64 + 1) as usize;
                if shown.len() < show {
                    shown.push(text);
                } else if slot < show {
                    shown[slot] = text;
                }
            }
        }
        println!("== {} ({} KB, surveyed in {} ms, {} regions): {}", f.name, f.snap.len() >> 10, f.took.as_millis(), f.model.regions.len(), tally.line());
        for i in &f.model.insights {
            println!("  file: {:.2} {} | {} | {}", i.confidence, i.id, i.title, i.detail);
        }
        shown.iter().for_each(|s| println!("{s}"));
        total.times.append(&mut tally.times);
        total.answered += tally.answered;
        total.slow += tally.slow;
        tally.ids.iter().for_each(|(id, n)| *total.ids.entry(id).or_default() += n);
    }
    println!("== all: {}", total.line());
    let mut ids: Vec<_> = total.ids.iter().collect();
    ids.sort_by_key(|i| std::cmp::Reverse(i.1));
    ids.iter().for_each(|(id, n)| println!("  {n:>7}  {id}"));
}

/// Our own test binary is a real executable that is always available.
fn own() -> Vec<u8> {
    std::fs::read(std::env::current_exe().unwrap()).unwrap()
}

fn random(n: usize, rng: &mut Rng) -> Vec<u8> {
    (0..n).map(|_| rng.below(256) as u8).collect()
}

/// The report in small: every file answers often, quickly and without contradicting itself.
#[test]
fn real_binaries() {
    let mut rng = Rng(7);
    let mut total = Tally::default();
    let mut files: Vec<File> = ["notepad.exe", "kernel32.dll", "stdole2.tlb", "locale.nls"].iter().filter_map(|n| File::open(&format!("C:/Windows/System32/{n}"))).collect();
    files.extend(File::open("C:/Windows/SysWOW64/kernel32.dll"));
    files.push(File::new("own", own()));
    for f in &files {
        let mut tally = Tally::default();
        for k in 0..400 {
            let cursor = f.position(&mut rng);
            let selection = (k % 5 == 0).then(|| cursor..(cursor + 1 + rng.below(300)).min(f.snap.len())).filter(|s| s.start < s.end);
            tally.ask(f, cursor, selection, k % 8 != 0);
        }
        println!("{}: {}", f.name, tally.line());
        if f.image.as_ref().is_some_and(|i| i.sections.iter().any(|s| s.exec)) {
            assert!((80..380).contains(&tally.answered), "{} answered {} of 400", f.name, tally.answered);
        }
        total.times.append(&mut tally.times);
    }
    // Several times what it takes on a busy machine, so only a real regression fails.
    let slack = if cfg!(debug_assertions) { 8 } else { 1 };
    assert!(total.percentile(0.5) < Duration::from_millis(slack), "median {:?}", total.percentile(0.5));
    assert!(total.percentile(0.99) < Duration::from_millis(6 * slack), "p99 {:?}", total.percentile(0.99));
}

#[test]
fn random_data_is_silent() {
    let mut rng = Rng(3);
    let f = File::new("random", random(1 << 20, &mut rng));
    let (mut plain, mut picked) = (Tally::default(), Tally::default());
    for k in 0..4000 {
        let cursor = f.position(&mut rng);
        plain.ask(&f, cursor, None, k % 2 == 0);
        picked.ask(&f, cursor, Some(cursor..(cursor + 2 + rng.below(100)).min(f.snap.len())).filter(|s| s.start < s.end), k % 2 == 0);
    }
    println!("cursor {:?}, selection {:?}", plain.ids, picked.ids);
    assert!(plain.answered <= 4, "{:?}", plain.ids);
    assert!(picked.answered <= 12, "{:?}", picked.ids);
}

/// A code section on its own, as dumped from memory or firmware.
#[test]
fn headerless_code() {
    let Some(f) = File::open("C:/Windows/System32/kernel32.dll") else { return };
    let img = f.image.clone().unwrap();
    let text = img.sections.iter().find(|s| s.exec).unwrap();
    let blob = File::with("dump", f.snap.slice(text.range()).into_owned(), None);
    assert_eq!(blob.model.arch.map(|a| a.0), Some(img.arch));
    assert!(blob.model.insights.iter().any(|i| i.id == "survey.arch"));
    let mut rng = Rng(5);
    let mut tally = Tally::default();
    for _ in 0..600 {
        let cursor = f.position(&mut rng) % blob.snap.len();
        tally.ask(&blob, cursor, None, true);
    }
    println!("{:?}", tally.ids);
    let guesses: usize = tally.ids.iter().filter(|(id, _)| !id.starts_with("code.")).map(|(_, n)| n).sum();
    assert!(guesses <= 12, "{:?}", tally.ids);
    assert!(tally.ids.get("code.function").is_some_and(|&n| n > 200), "{:?}", tally.ids);
}

#[test]
fn hidden_text_offers_to_decode() {
    let Some(f) = File::open("C:/Windows/System32/crypt32.dll") else { return };
    let mut data = f.snap.all().into_owned();
    let img = f.image.clone().unwrap();
    let s = img.sections.iter().find(|s| s.name == ".rdata").unwrap();
    // Somewhere the cursor currently gets no answer, so that nothing else explains the bytes.
    let at = (s.offset + 0x1000..s.offset + s.size).step_by(0x140).find(|&a| (0..64).step_by(16).all(|d| f.live(a + d, None, true).is_empty())).unwrap();
    let text = b"Connecting to the update server at https://example.com/gate.php with user agent Mozilla/5.0";
    for (i, c) in text.iter().enumerate() {
        data[at as usize + i] = c ^ 0x5A;
    }
    let f = File::new("planted", data);
    let out = f.live(at + 40, None, true);
    let hit = out.first().unwrap_or_else(|| panic!("nothing at {at:X}"));
    assert_eq!(hit.id, "xor", "{out:#?}");
    let Some((_, smart::Suggestion::Decode { range, op, key })) = &hit.action else { panic!("{hit:#?}") };
    let mut b = f.snap.slice(range.clone()).into_owned();
    hexed::re::patch::apply(&mut b, *op, key);
    assert!(String::from_utf8_lossy(&b).contains("update server"), "{hit:#?}");
}

/// The image and survey lag behind edits by half a second or more.
#[test]
fn stale_analysis_never_panics() {
    let mut rng = Rng(var("SMART_SEED", 11u64));
    let files = "C:/Windows/System32/notepad.exe;C:/Windows/SysWOW64/cmd.exe;C:/Windows/System32/lxss/lib/libnvidia-ml.so.1;own";
    for path in var("SMART_FILES", files.to_string()).split(';') {
        let Some(mut f) = File::open(path).or_else(|| (path == "own").then(|| File::new("own", own()))) else { continue };
        let full = f.snap.all().into_owned();
        for round in 0..var("SMART_ROUNDS", 12) {
            let mut data = full.clone();
            for _ in 0..data.len() / 200 {
                let i = rng.below(data.len() as u64) as usize;
                data[i] = rng.below(256) as u8;
            }
            if round % 3 == 1 {
                data.truncate(rng.below(full.len() as u64) as usize);
            }
            if round % 3 == 2 {
                // Damaged headers, parsed as they are.
                for i in 0x40..0x400.min(data.len()) {
                    if rng.below(24) == 0 {
                        data[i] = rng.below(256) as u8;
                    }
                }
                f = File::new("damaged", data);
            } else {
                f.snap = Buffer::from_vec(data).snapshot();
            }
            for _ in 0..120 {
                let cursor = rng.below(f.snap.len() + 2);
                f.live(cursor, None, true);
                f.live(cursor, Some(cursor..cursor + rng.below(400)), round % 2 == 0);
            }
        }
    }
}

#[test]
fn edges() {
    for data in [vec![], vec![0], b"MZ".to_vec(), vec![0xFF; 7], (0..=255).collect()] {
        let f = File::new("tiny", data);
        let n = f.snap.len();
        for cursor in [0, 1, n.saturating_sub(1), n, n + 1, u64::MAX] {
            for selection in [None, Some(0..0), Some(0..n), Some(n..n + 5), Some(Range { start: 5, end: 2 }), Some(0..u64::MAX), Some(u64::MAX - 1..u64::MAX)] {
                let out = f.live(cursor, selection, true);
                assert!(out.len() <= 4);
            }
        }
    }
    let f = File::new("own", own());
    // Whatever is answered must be inside the file, however wrong the image is.
    let half = File { name: "half".into(), snap: Buffer::from_vec(f.snap.slice(0..f.snap.len() / 2).into_owned()).snapshot(), image: f.image.clone(), model: f.model.clone(), took: f.took };
    let (mut rng, mut tally) = (Rng(17), Tally::default());
    (0..400).for_each(|_| drop(tally.ask(&half, rng.below(half.snap.len()), None, true)));
    assert!(f.live(f.snap.len(), None, true).is_empty());
}

/// Undone and patched files are chains of pieces, which makes every read a copy.
#[test]
fn heavily_edited_file_stays_quick() {
    let mut rng = Rng(13);
    let mut b = Buffer::from_vec(own());
    for _ in 0..5000 {
        let at = rng.below(b.len());
        b.overwrite(at, &[rng.below(256) as u8], false);
    }
    let mut f = File::new("edited", b.snapshot().all().into_owned());
    f.snap = b.snapshot();
    let mut tally = Tally::default();
    for _ in 0..500 {
        let cursor = f.position(&mut rng);
        tally.ask(&f, cursor, None, true);
    }
    println!("{}", tally.line());
    assert!(tally.percentile(0.95) < Duration::from_millis(if cfg!(debug_assertions) { 60 } else { 8 }), "{}", tally.line());
}

/// 100 MB of ordinary content in about a second, and nothing left running after a cancel.
#[test]
#[ignore = "slow without optimisation"]
fn survey_of_a_large_file() {
    let Some(f) = File::open("C:/Windows/System32/ntoskrnl.exe") else { return };
    let mut data = f.snap.all().into_owned();
    let one = data.clone();
    while data.len() < 100 << 20 {
        data.extend_from_slice(&one);
    }
    let f = File::new("large", data);
    println!("{} MB surveyed in {:?}, {} regions", f.snap.len() >> 20, f.took, f.model.regions.len());
    assert!(f.took < Duration::from_secs(5));
    let (tx, rx) = std::sync::mpsc::channel();
    let (snap, image) = (f.snap.clone(), f.image.clone());
    let job = Job::spawn(|| (), move |t| {
        smart::model(&snap, image.as_ref(), t);
        let _ = tx.send(());
    });
    std::thread::sleep(Duration::from_millis(30));
    let start = Instant::now();
    drop(job);
    rx.recv().unwrap();
    println!("cancelled after {:?}", start.elapsed());
}

/// Dragging a selection asks again on every frame, whatever its size.
#[test]
fn large_selections_stay_quick() {
    let mut files = vec![File::new("own", own()), File::new("zeros", vec![0; 8 << 20]), File::new("random", random(8 << 20, &mut Rng(19)))];
    files.push(File::new("text", b"the quick brown fox jumps over the lazy dog, again and again\r\n".repeat(100_000)));
    files.push(File::new("base64", b"TVqQAAMAAAAEAAAA//8AALgAAAAAAAAAQAAAAAAAAAAAAAAA".repeat(100_000)));
    files.extend(["shell32.dll", "locale.nls"].iter().filter_map(|n| File::open(&format!("C:/Windows/System32/{n}"))));
    for f in &files {
        let len = f.snap.len();
        let mut tally = Tally::default();
        for (a, b) in [(0, len), (1, len), (len / 2, len), (len / 3, len / 3 + (250 << 10)), (len / 5, len / 5 + 70_000), (len / 7, len / 7 + 5000)] {
            let s = a..b.min(len);
            for cursor in [s.start, s.end - 1] {
                tally.ask(f, cursor, Some(s.clone()), true);
            }
        }
        println!("{}: {}", f.name, tally.line());
        assert!(tally.percentile(1.0) < Duration::from_millis(if cfg!(debug_assertions) { 150 } else { 15 }), "{} {}", f.name, tally.line());
    }
}

fn put(d: &mut [u8], at: usize, b: &[u8]) {
    d[at..at + b.len()].copy_from_slice(b);
}

/// Addresses near the top of the address space must not overflow.
#[test]
fn image_base_at_the_end_of_memory() {
    let Some(f) = File::open("C:/Windows/System32/notepad.exe") else { return };
    let mut d = f.snap.all().into_owned();
    let nt = u32::from_le_bytes(d[0x3C..0x40].try_into().unwrap()) as usize;
    put(&mut d, nt + 24 + 24, &0xFFFF_FFFF_FFF0_0000u64.to_le_bytes());
    let f = File::new("high base", d);
    assert!(f.image.is_some());
    // Code, imports, vtables, guard tables and unwind data all have their own arithmetic.
    for c in (0..f.snap.len()).step_by(148).chain([0x29000, 0x29820, 0x29870, 0x2A78C]) {
        f.live(c, None, true);
        f.live(c, Some(c..c + 64), false);
    }
}

/// An ELF file with one section that claims to be larger than any file.
#[test]
fn section_larger_than_memory() {
    for flags in [2u64, 6] {
        let mut d = vec![0u8; 64];
        put(&mut d, 0, b"\x7FELF\x02\x01\x01");
        for (at, v) in [(16, 2u16), (18, 62), (20, 1), (52, 64), (58, 64), (60, 2)] {
            put(&mut d, at, &v.to_le_bytes());
        }
        d.extend((0..4096).map(|i| (i * 7 + i / 13) as u8));
        let table = d.len() as u64;
        put(&mut d, 40, &table.to_le_bytes());
        let mut h = [0u8; 128];
        h[64 + 4] = 1;
        for (at, v) in [(8, flags), (16, 0x40_0000), (24, 0x40), (32, u64::MAX - 8)] {
            put(&mut h, 64 + at, &v.to_le_bytes());
        }
        d.extend(h);
        let f = File::new("elf", d);
        assert!(f.image.is_some());
        for c in (0..f.snap.len()).step_by(16) {
            check(&f, &f.live(c, None, true), c, None);
            check(&f, &f.live(c, Some(c..c + 64), true), c, Some(c..c + 64));
        }
    }
}

/// Selections that once kept a frame waiting for up to 9 ms.
#[test]
fn selected_fonts_and_code_stay_quick() {
    for (path, c, n, raw) in [
        ("C:/Windows/Fonts/segoeui.ttf", 0x17AB3u64, 45402u64, false),
        ("C:/Windows/Fonts/segoeui.ttf", 0xE105, 34491, false),
        ("C:/Windows/System32/crypt32.dll", 0x172724, 104_726, false),
        ("C:/Windows/System32/crypt32.dll", 0x14C102, 4442, true),
        ("C:/Windows/System32/ntdll.dll", 0x1806D8, 182_789, true),
    ] {
        let Some(mut f) = File::open(path) else { continue };
        if raw {
            f = File::with(&f.name, f.snap.all().into_owned(), None);
        }
        let s = c.min(f.snap.len())..(c + n).min(f.snap.len());
        let took = (0..9).map(|_| {
            let t = Instant::now();
            f.live(c, Some(s.clone()), true);
            t.elapsed()
        });
        let took = took.min().unwrap();
        println!("{path} at {c:X}: {took:?}");
        assert!(took < Duration::from_millis(if cfg!(debug_assertions) { 90 } else { 5 }), "{path} at {c:X}: {took:?}");
    }
}

/// Closing a file must not leave its survey running.
#[test]
fn a_cancelled_survey_stops() {
    let mut data = own();
    let one = data.clone();
    while data.len() < 24 << 20 {
        data.extend_from_slice(&one);
    }
    for image in [image::parse(&data).map(Arc::new), None] {
        let snap = Buffer::from_vec(data.clone()).snapshot();
        for wait in [5, 40, 150] {
            // The machine may be busy, so the best of a few counts.
            let late = (0..3).map(|_| {
                let (tx, rx) = std::sync::mpsc::channel();
                let (s, i) = (snap.clone(), image.clone());
                let job = Job::spawn(|| (), move |t| {
                    smart::model(&s, i.as_ref(), t);
                    let _ = tx.send(());
                });
                std::thread::sleep(Duration::from_millis(wait));
                let start = Instant::now();
                drop(job);
                rx.recv().unwrap();
                start.elapsed()
            });
            let late = late.min().unwrap();
            println!("stopped {late:?} after a cancel at {wait} ms");
            assert!(late < Duration::from_millis(if cfg!(debug_assertions) { 1500 } else { 150 }), "{late:?}");
        }
    }
}
