//! Numbers that lead somewhere, against the files Windows ships.
use hexed::{
    core::{buffer::Snapshot, jobs::Token},
    re::{
        image::{self, Arch, Image, Section},
        links::{self, Input, land},
        smart,
        types::{Anchor, Env, Mark, Marks, Origin, Type, Types, parse, read, recognise, win32},
    },
};
use rayon::prelude::*;
use std::{ops::Range, path::PathBuf, sync::Arc};

#[path = "links/single.rs"]
mod single;

/// Every n-th program and library Windows ships, 64 and 32 bits.
fn system_files(count: usize) -> Vec<PathBuf> {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()));
    let mut v = vec![];
    for dir in ["System32", "SysWOW64"] {
        let is = |p: &PathBuf| p.extension().is_some_and(|e| ["dll", "exe"].iter().any(|x| e.eq_ignore_ascii_case(x))) && p.metadata().is_ok_and(|m| m.len() < 24 << 20);
        let mut all: Vec<PathBuf> = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path()).filter(is).collect();
        all.sort();
        let step = (all.len().saturating_mul(2) / count).max(1);
        v.extend(all.into_iter().step_by(step));
    }
    v
}

/// A file and all that its headers say.
struct File {
    snap: Snapshot,
    image: Option<Arc<Image>>,
    types: Types,
    marks: Marks,
}

impl File {
    fn new(data: Vec<u8>) -> Self {
        let image = image::parse(&data).map(Arc::new);
        let snap = Snapshot::from_vec(data);
        let ptr = image.as_ref().map_or(8, |i| i.arch.ptr_size() as u8);
        let types = Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] };
        let marks = Marks::new(recognise::survey(&Env { snap: &snap, types: &types, image: image.as_deref(), big_endian: false }, &Token::default()));
        Self { snap, image, types, marks }
    }
    fn input(&self) -> Input<'_> {
        Input { env: Env { snap: &self.snap, types: &self.types, image: self.image.as_deref(), big_endian: false }, marks: &self.marks, here: None }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 16
    }
}

/// How often numbers that mean nothing lead to a beginning. Proof has to be rarer than that.
#[test]
fn chance() {
    let shares: Vec<Vec<f64>> = system_files(200)
        .par_iter()
        .filter_map(|p| {
            let f = File::new(std::fs::read(p).ok()?);
            let (input, image) = (f.input(), f.image.as_ref()?);
            let size = image.span()?.end - image.base;
            let mut r = Random(size);
            // Numbers in files are mostly round, so the likelier of the two counts.
            let share = |r: &mut Random, kind, step: u64| {
                let hit = (0..4000).filter(|_| image.va_to_offset(image.base + r.next() % size / step * step).is_some_and(|o| land::begins(&input, o, kind))).count();
                hit as f64 / 4000.0
            };
            Some(land::Kind::ALL.iter().flat_map(|&k| [1, 4, 16].map(|s| share(&mut r, k, s))).collect())
        })
        .collect();
    println!("{} files; share of random numbers that hit, median and 90th percentile, any / multiple of 4 / of 16", shares.len());
    for (i, k) in land::Kind::ALL.iter().enumerate() {
        let of = |s: usize| {
            let mut v: Vec<f64> = shares.iter().map(|f| f[i * 3 + s]).collect();
            v.sort_by(f64::total_cmp);
            (v[v.len() / 2], v[v.len() * 9 / 10])
        };
        let all = [of(0), of(1), of(2)];
        println!("{k:?}: {}", all.map(|(m, h)| format!("{:.2}% {:.2}%", m * 100.0, h * 100.0)).join("  /  "));
        assert!(all.iter().all(|a| a.1 <= k.chance()), "{k:?} is met more often than it is taken for");
    }
}

/// Offset and size of each data directory.
fn directories(data: &[u8]) -> Vec<(u64, u64)> {
    let env = Env { snap: &Snapshot::from_vec(data[..data.len().min(0x2000)].to_vec()), types: &Types::default(), image: None, big_endian: false };
    links::module::headers(&env, 0).map_or(vec![], |h| h.directories)
}

/// A file as the loader lays it out, at another address if one is given.
fn mapped(data: &[u8], image: &Image, base: u64) -> Vec<u8> {
    let end = image.span().map_or(0, |s| s.end - image.base) as usize;
    let mut out = vec![0; end];
    for s in &image.sections {
        let n = s.size.min(s.vsize.next_multiple_of(0x1000)) as usize;
        let at = (s.va - image.base) as usize;
        let n = n.min(end - at);
        out[at..at + n].copy_from_slice(&data[s.offset as usize..s.offset as usize + n]);
    }
    let delta = base.wrapping_sub(image.base);
    let (mut at, size) = directories(data).get(5).map_or((0, 0), |d| (d.0 as usize, d.1 as usize));
    let stop = at + size;
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    while at + 8 <= stop && delta != 0 {
        let (page, len) = (u32_at(&out, at), u32_at(&out, at + 4).max(8));
        for i in (at + 8..at + len).step_by(2) {
            let v = u16::from_le_bytes([out[i], out[i + 1]]) as usize;
            let w = match v >> 12 {
                10 => 8,
                3 => 4,
                _ => continue,
            };
            let p = page + (v & 0xFFF);
            let old = out[p..p + w].iter().rev().fold(0u64, |v, &b| v << 8 | b as u64);
            out[p..p + w].copy_from_slice(&old.wrapping_add(delta).to_le_bytes()[..w]);
        }
        at += len;
    }
    out
}

#[derive(Default, Debug)]
struct Score {
    files: usize,
    found: usize,
    /// Modules where a stretch of bytes got a wrong place.
    wrong: usize,
    based: usize,
    wrong_base: usize,
    /// Taken for 64 bits instead of 32, or the other way round.
    other_width: usize,
    /// Bytes of sections, and those with the right place.
    bytes: usize,
    placed: usize,
    exports: usize,
    exports_found: usize,
}

/// Every system file with its headers wiped, as a file and as it is in memory.
#[test]
fn modules_without_headers() {
    find_modules(400);
}

#[test]
#[ignore = "reads every program of Windows"]
fn modules_without_headers_everywhere() {
    find_modules(usize::MAX);
}

fn find_modules(files: usize) {
    let files = system_files(files);
    for (what, memory) in [("as files", false), ("in memory, moved", true)] {
        let start = std::time::Instant::now();
        let all: Vec<(String, Score)> = files
            .par_iter()
            .filter_map(|p| {
                let mut data = std::fs::read(p).ok()?;
                let truth = image::parse(&data)?;
                let wide = truth.format == "PE32+";
                // Without relocations it stays where it was made for.
                let fixed = directories(&data).get(5).is_none_or(|d| d.0 == 0);
                let base = if !memory || fixed { truth.base } else if wide { 0x7FF6_1230_0000 } else { 0x6A3_0000 };
                let rva = |o: u64| if memory { Some(o) } else { truth.offset_to_va(o).map(|v| v - truth.base) };
                if memory {
                    data = mapped(&data, &truth, base);
                }
                let headers = truth.sections.first()?.size as usize;
                data[..headers].fill(0);
                let mut s = Score { files: 1, ..Default::default() };
                let exports = truth.symbols.iter().any(|s| s.kind == image::SymbolKind::Export && s.va != 0 && !s.name.starts_with('('));
                s.exports = exports as usize;
                let mut say = String::new();
                let places = || (0..data.len() as u64).step_by(0x200).filter_map(|o| Some((o, rva(o)?)));
                s.bytes = places().count();
                if let Some(i) = image::parse(&data) {
                    s.placed = places().filter(|&(o, r)| i.offset_to_va(o).is_some_and(|v| v - i.base == r)).count();
                    s.found = 1;
                    s.exports_found = (exports && i.regions.iter().any(|r| r.name == "Export directory")) as usize;
                    let bad = i.sections.iter().filter(|s| s.name != "unknown").flat_map(|s| s.range().step_by(0x200)).find(|&o| {
                        let real = rva(o);
                        real.is_some() && i.offset_to_va(o).map(|v| v - i.base) != real
                    });
                    s.wrong = bad.is_some() as usize;
                    s.other_width = (i.arch != truth.arch && i.arch != Arch::Other && truth.arch.is_x86()) as usize;
                    s.based = (i.base == base) as usize;
                    s.wrong_base = (i.base != 0 && i.base != base) as usize;
                    if s.wrong + s.wrong_base + s.other_width > 0 {
                        say = format!("{}: base {:X} for {base:X}, first wrong place {bad:X?} {:?} {:?}", p.display(), i.base, i.modules[0], i.sections.iter().map(|s| (s.name.clone(), s.offset, s.va.saturating_sub(i.base))).collect::<Vec<_>>());
                    }
                }
                Some((say, s))
            })
            .collect();
        let sum = |f: fn(&Score) -> usize| all.iter().map(|a| f(&a.1)).sum::<usize>();
        println!("{what}: {} modules, {} found, {} with a wrong place, {}% of all bytes placed, {} with their base, {} with a wrong base, {} with a wrong width; {} of {} export directories; {:?}", sum(|s| s.files), sum(|s| s.found), sum(|s| s.wrong), sum(|s| s.placed) * 100 / sum(|s| s.bytes), sum(|s| s.based), sum(|s| s.wrong_base), sum(|s| s.other_width), sum(|s| s.exports_found), sum(|s| s.exports), start.elapsed());
        for (say, _) in all.iter().filter(|a| a.1.wrong_base + a.1.other_width > 0).chain(all.iter().filter(|a| !a.0.is_empty()).step_by(4)).take(12) {
            println!("  {say}");
        }
        assert_eq!(sum(|s| s.wrong_base), 0);
        assert!(sum(|s| s.other_width) * 1000 <= sum(|s| s.files));
        assert!(sum(|s| s.wrong) * 100 <= sum(|s| s.files), "bytes of too many modules get a wrong place");
        assert!(sum(|s| s.found) * 100 >= sum(|s| s.files) * 95 && sum(|s| s.exports_found) * 100 >= sum(|s| s.exports) * 95);
    }
}

/// What the headers of a library say about its exports, to compare with.
struct Truth {
    names: u64,
    /// Number of a name in the middle, that name, and the place its function starts.
    index: u64,
    name: String,
    function: u64,
}

/// kernel32.dll walked from the export directory to one function, over nothing but links.
fn walk(f: &File, t: &Truth, what: &str) {
    let input = f.input();
    let link = |at: u64| links::at(&input, at).into_iter().next().unwrap_or_else(|| panic!("{what}: nothing at {at:X}"));
    let dir = f.marks.all().iter().find(|m| m.name == "Export directory").unwrap_or_else(|| panic!("{what}: no export directory")).range.start;
    let names = link(dir + 32);
    assert_eq!((names.say.clone(), names.sure), (format!("{} names", t.names), 1.0), "{what}");
    assert_eq!(names.count.as_ref().map(|c| c.0.clone()), Some(dir + 24..dir + 28), "{what}");
    let first = names.target.unwrap();
    // The table knows its length and what stands beside each name.
    let table = links::table(&input, first + 8).unwrap();
    assert_eq!((table.range.clone(), table.count, table.say()), (first..first + t.names * 4, t.names, format!("{} names", t.names)), "{what}");
    let row = table.row(&input, t.index).unwrap();
    assert_eq!((&row.cells[0].text, row.cells[2].target), (&t.name, Some(t.function)), "{what}");
    // The insights ask the same source, so they cannot say anything else.
    let insights = smart::live(&smart::Input { snap: &f.snap, image: f.image.as_ref(), model: None, cursor: first + 8, selection: None, little_endian: true, arch: f.image.as_ref().unwrap().arch, known: None });
    assert!(insights.iter().any(|i| i.id == "layout.rvas" && i.title == format!("{} names", t.names)), "{what}: {insights:?}");
    let name = link(first + t.index * 4);
    assert_eq!(name.say, format!("\"{}\"", t.name), "{what}");
    // The ordinal says whose number it is, leads to the slot, and that to the function.
    let ordinals = link(dir + 36).target.unwrap();
    let ordinal = link(ordinals + t.index * 2);
    assert!(ordinal.say.starts_with(&format!("{}, ordinal ", t.name)), "{what}: {}", ordinal.say);
    assert_eq!(link(ordinal.target.unwrap()).target, Some(t.function), "{what}");
}

#[test]
fn the_way_to_an_export_without_headers() {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap());
    for dir in ["System32", "SysWOW64"] {
        let data = std::fs::read(root.join(dir).join("kernel32.dll")).unwrap();
        let known = File::new(data.clone());
        let image = known.image.as_ref().unwrap();
        let dir_at = known.marks.all().iter().find(|m| m.name == "Export directory").unwrap().range.start as usize;
        let u32_at = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as u64;
        let place = |rva: u64| image.va_to_offset(image.base + rva).unwrap();
        let count = u32_at(dir_at + 24);
        let text = |i: u64| {
            let at = place(u32_at((place(u32_at(dir_at + 32)) + i * 4) as usize)) as usize;
            data[at..].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect::<String>()
        };
        let index = (0..count).find(|&i| text(i) == "GetTickCount").unwrap();
        let slot = u32_at((place(u32_at(dir_at + 36)) + index * 2) as usize) & 0xFFFF;
        let function = place(u32_at((place(u32_at(dir_at + 28)) + slot * 4) as usize));
        let truth = Truth { names: count, index, name: text(index), function };
        walk(&known, &truth, dir);

        // The first two letters wiped, as some protectors do. The way starts at the very beginning.
        let mut d = data.clone();
        d[..2].fill(0);
        let f = File::new(d);
        walk(&f, &truth, &format!("{dir}, no MZ"));
        let nt = links::at(&f.input(), 0x3C)[0].target.unwrap();
        assert_eq!(&*f.snap.slice(nt..nt + 4), b"PE\0\0");
        let directory = links::at(&f.input(), nt + 24 + if dir == "System32" { 112 } else { 96 });
        assert_eq!(directory[0].target, Some(dir_at as u64));

        // All headers wiped, as a file.
        let headers = image.sections[0].size as usize;
        let mut d = data.clone();
        d[..headers].fill(0);
        walk(&File::new(d), &truth, &format!("{dir}, no headers"));

        // As memory saved to a file, at another base.
        let base = if dir == "System32" { 0x7FF6_1230_0000 } else { 0x6A3_0000 };
        let mut d = mapped(&data, image, base);
        d[..headers].fill(0);
        let there = Truth { function: image.offset_to_va(truth.function).unwrap() - image.base, name: truth.name.clone(), ..truth };
        let f = File::new(d.clone());
        walk(&f, &there, &format!("{dir}, moved"));
        assert_eq!(f.image.as_ref().unwrap().base, base);

        // And in the memory of a program, with other things around it.
        let mut sections = vec![];
        for (i, s) in image.sections.iter().enumerate() {
            let start = s.va - image.base;
            let end = image.sections.get(i + 1).map_or(d.len() as u64, |n| n.va - image.base);
            // Pages of one section need not be one region.
            for at in (start..end).step_by(0x40000) {
                let size = (end - at).min(0x40000);
                sections.push(Section { offset: 0x5000 + at, size, va: base + at, vsize: size, read: true, exec: s.exec, ..Default::default() });
            }
        }
        sections.insert(0, Section { offset: 0, size: 0x5000, va: 0x20_0000, vsize: 0x5000, read: true, write: true, ..Default::default() });
        let live = Image::live(image.arch, 0x40_0000, None, sections, vec![]);
        let snap = Snapshot::from_vec([vec![7u8; 0x5000], d].concat());
        let env = Env { snap: &snap, types: &known.types, image: Some(&live), big_endian: false };
        assert_eq!(links::bases::find(&env, 0x20_0010, &Token::default()).map(|f| f.0), None);
        let start = std::time::Instant::now();
        let (module, directories) = links::bases::find(&env, base + 0x9_0000, &Token::default()).unwrap();
        println!("{dir}: {} at {:X}, {} in {:?}", module.name, module.range.start, module.why, start.elapsed());
        assert_eq!((module.range.start, &*module.name), (base, "KERNEL32.dll"));
        let live = live.with_module(module, directories);
        let mut f = File { marks: Marks::default(), snap, image: Some(Arc::new(live)), types: known.types.clone() };
        f.marks = Marks::new(recognise::survey(&f.input().env, &Token::default()));
        walk(&f, &Truth { function: there.function + 0x5000, ..there }, &format!("{dir}, in memory"));
    }
}

/// The arrays of offsets and pointers that the format of a file names, as (place, range, what
/// they lead to).
fn named_tables(f: &File) -> Vec<(&Mark, Type)> {
    let is = |m: &&Mark| m.origin == Origin::Known && m.range.end - m.range.start >= 6 * 4;
    let of = |m: &Mark| match &m.ty {
        Type::Array(t, _) => match &**t {
            Type::Offset(_, _, to) | Type::Pointer(to) => Some((**to).clone()),
            Type::Named(n) if n.starts_with("IMAGE_THUNK") => Some(Type::Named("IMAGE_IMPORT_BY_NAME".into())),
            _ => None,
        },
        _ => None,
    };
    f.marks.all().iter().filter(is).filter_map(|m| Some((m, of(m)?))).collect()
}

/// Tables have to be found again by their values alone, and nothing else may be taken for one.
#[test]
fn tables_by_values() {
    find_tables(300);
}

#[test]
#[ignore = "reads every program of Windows"]
fn tables_by_values_everywhere() {
    find_tables(usize::MAX);
}

fn find_tables(files: usize) {
    let start = std::time::Instant::now();
    let none = Marks::default();
    let all: Vec<_> = system_files(files)
        .par_iter()
        .filter_map(|p| {
            let f = File::new(std::fs::read(p).ok()?);
            let image = f.image.as_ref()?;
            let mut data = f.snap.all().into_owned();
            data[..image.sections[0].size as usize].fill(0);
            let hidden = Snapshot::from_vec(data);
            let blind = Input { marks: &none, env: Env { snap: &hidden, ..f.input().env }, here: None };
            // Name tables, tables of functions and those of imports: how many, found, and exactly.
            let mut score = [[0usize; 3]; 3];
            let mut said = vec![];
            for (m, to) in named_tables(&f) {
                let k = match to {
                    Type::Array(..) => 0,
                    Type::Function => 1,
                    _ => 2,
                };
                // Tables with little in them prove nothing.
                let size = f.types.size_of(match &m.ty { Type::Array(t, _) => t, t => t });
                let count = (m.range.end - m.range.start) / size;
                if count < 8 || image.section_at(m.range.start).is_none_or(|s| s.exec) || m.name.contains("address table") && k == 1 && !m.name.starts_with("Export") {
                    continue;
                }
                score[k][0] += 1;
                let Some(t) = links::table(&blind, m.range.start + count / 2 * size) else { continue };
                let exact = t.range.start.abs_diff(m.range.start) <= size && t.range.end.abs_diff(m.range.end) <= size;
                score[k][1] += 1;
                score[k][2] += exact as usize;
            }
            // Places all over the data, against what is known to be there.
            let (mut wrong, mut asked, mut resources) = (0, 0, [0; 2]);
            for s in image.sections.iter().filter(|s| !s.exec && s.va != 0 && s.name != "headers") {
                for pos in s.range().step_by(((s.size / 400).max(4) & !3) as usize) {
                    let Some(m) = f.marks.at(pos).last().copied().filter(|m| m.origin == Origin::Known) else { continue };
                    let plain = match &m.ty {
                        Type::Array(t, _) => matches!(**t, Type::Prim(_)),
                        Type::Named(n) => ["RUNTIME_FUNCTION", "UNWIND_INFO", "IMAGE_IMPORT_BY_NAME"].contains(&&**n),
                        _ => false,
                    };
                    if !plain || m.name.starts_with("Import") || m.name.starts_with("Export ordinal") {
                        continue;
                    }
                    let t = links::table(&blind, pos);
                    // What a program keeps in its resources may well be a table, so nobody can tell.
                    if m.name.starts_with("Resource,") {
                        resources[0] += 1;
                        resources[1] += t.is_some() as usize;
                        continue;
                    }
                    asked += 1;
                    if let Some(t) = t {
                        wrong += 1;
                        said.push(format!("{}: {pos:X} is {} ({}), said {} {:X?} {:?} {}", p.display(), m.name, read::name(&m.ty), t.say(), t.range, t.from, t.why));
                    }
                }
            }
            Some((score, asked, wrong, said, resources))
        })
        .collect();
    for (k, what) in ["names", "functions", "imports"].into_iter().enumerate() {
        let sum = |i: usize| all.iter().map(|a| a.0[k][i]).sum::<usize>();
        println!("tables of {what}: {} there, {} found, {} with the exact ends", sum(0), sum(1), sum(2));
        assert!(sum(1) * 4 >= sum(0) * 3, "too few tables of {what}");
    }
    let (asked, wrong) = (all.iter().map(|a| a.1).sum::<usize>(), all.iter().map(|a| a.2).sum::<usize>());
    let resources = [0, 1].map(|i| all.iter().map(|a| a.4[i]).sum::<usize>());
    println!("{} files, {asked} places with other data, {wrong} taken for a table, and {} of {} in resources; {:?}", all.len(), resources[1], resources[0], start.elapsed());
    for s in all.iter().flat_map(|a| &a.3).step_by(1 + wrong / 30) {
        println!("  {s}");
    }
    assert!(wrong * 10_000 <= asked, "other data is taken for tables");
}

/// Bytes without any table: random, text, packed, pixels, sound and counters.
fn noise() -> Vec<(&'static str, Vec<u8>)> {
    let mut r = Random(77);
    let n = 1 << 20;
    let random: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
    let words = ["the", "offset", "of", "a", "module", "and", "its", "name", "table", "0x1000", "\r\n"];
    let mut text = vec![];
    while text.len() < n {
        text.extend(words[r.next() as usize % words.len()].as_bytes());
        text.push(b' ');
    }
    // Strings with their ends, which any small number may hit.
    let mut strings = vec![];
    while strings.len() < n {
        strings.extend(words[r.next() as usize % words.len()].as_bytes());
        strings.push(0);
    }
    let small = |r: &mut Random, max: u64| -> Vec<u8> { (0..n / 4).flat_map(|_| ((r.next() % max) as u32).to_le_bytes()).collect() };
    let pixels: Vec<u8> = (0..n / 4).flat_map(|i| { let (x, y) = (i % 512, i / 512); [x as u8 / 2, y as u8, (x ^ y) as u8, 0xFF] }).collect();
    let sound: Vec<u8> = (0..n / 2).flat_map(|i| (((i as f32 * 0.05).sin() * 9000.0) as i16 + (r.next() % 64) as i16).to_le_bytes()).collect();
    let counting: Vec<u8> = (0..n as u32 / 4).flat_map(|i| (i * 12).to_le_bytes()).collect();
    // Numbers of every small size right beside a great many strings.
    let mixed = [strings.clone(), small(&mut r, n as u64), small(&mut r, 1 << 16)].concat();
    let steps: Vec<u8> = {
        let mut v = 0u32;
        (0..n / 8).flat_map(|_| { v += r.next() as u32 % 9; v.to_le_bytes() }).collect()
    };
    let rising = [strings.clone(), steps].concat();
    vec![("random", random), ("text", text), ("strings", strings), ("small numbers", small(&mut r, 1 << 20)), ("pixels", pixels), ("sound", sound), ("counting", counting), ("strings and numbers", mixed), ("strings and rising numbers", rising)]
}

#[test]
fn noise_has_no_tables_and_no_modules() {
    let types = Types { libs: vec![win32::lib(8), recognise::lib(8)] };
    let mut data = noise();
    // What compressors make, and pictures: whatever Windows has.
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap());
    for dir in ["Web/Wallpaper/Windows", "Web/Screen", "Media", "Fonts", "servicing/LCU", "Cursors"] {
        let files = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path());
        for p in files.filter(|p| p.extension().is_some_and(|e| ["jpg", "png", "wav", "cat", "cab", "ani", "cur"].iter().any(|x| e.eq_ignore_ascii_case(x)))).take(8) {
            data.extend(std::fs::read(&p).ok().map(|b| ("system file", b)));
        }
    }
    println!("{} pieces, {} MB", data.len(), data.iter().map(|d| d.1.len()).sum::<usize>() >> 20);
    let wrong: Vec<String> = data
        .par_iter()
        .flat_map_iter(|(what, d)| {
            let snap = Snapshot::from_vec(d.clone());
            let none = Marks::default();
            let input = Input { env: Env { snap: &snap, types: &types, image: None, big_endian: false }, marks: &none, here: None };
            let mut said = vec![];
            if let Some(i) = image::parse(d) {
                said.push(format!("{what}: taken for {} {:?}", i.format, i.modules));
            }
            for pos in (0..d.len() as u64).step_by((d.len() / 20_000).max(4)) {
                said.extend(links::table(&input, pos).map(|t| format!("{what} at {pos:X}: {} {:X?} {}", t.say(), t.range, t.why)));
                said.extend(links::at(&input, pos).first().filter(|l| l.sure >= links::CERTAIN).map(|l| format!("{what} at {pos:X}: {l:?}")));
            }
            said
        })
        .collect();
    assert!(wrong.is_empty(), "{} claims, such as {:#?}", wrong.len(), &wrong[..wrong.len().min(9)]);
}

/// A table of offsets that count from its own start, in either byte order, with its length before it.
#[test]
fn string_tables_with_a_base_of_their_own() {
    let types = Types { libs: vec![win32::lib(8)] };
    let names = ["open", "close", "read_all", "write", "seek", "tell", "flush", "stat", "rename", "unlink", "mkdir", "rmdir"];
    for big in [false, true] {
        let bytes = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let mut r = Random(3);
        let mut d: Vec<u8> = (0..400).map(|_| r.next() as u8 | 0x80).collect();
        d.extend(bytes(names.len() as u32));
        let start = d.len() as u64;
        let mut at = names.len() as u32 * 4;
        for n in names {
            d.extend(bytes(at));
            at += n.len() as u32 + 1;
        }
        let text = names.map(|n| format!("{n}\0")).concat();
        d.extend(text.as_bytes());
        d.extend([0xFF; 64]);
        let snap = Snapshot::from_vec(d);
        let none = Marks::default();
        let input = Input { env: Env { snap: &snap, types: &types, image: None, big_endian: big }, marks: &none, here: None };
        let t = links::table(&input, start + 17).unwrap();
        assert_eq!((t.range.clone(), t.base, t.say().as_str(), t.length.clone()), (start..start + 48, start, "12 offsets to strings", Some(start - 4..start)), "{big}");
        assert_eq!(t.ty().map(|t| read::name(&t)).as_deref(), Some("TABLE(char[])[12]"));
        assert_eq!(t.row(&input, 2).unwrap().cells[1].text, "\"read_all\"");
        let l = &links::at(&input, start + 9)[0];
        assert_eq!((&*l.say, l.at.clone()), ("\"read_all\"", start + 8..start + 12));
        assert!(l.sure >= links::CERTAIN);
        assert_eq!(links::within(&input, 0..snap.len()).len(), 12);
        // Without the table a number is only offered, and what the user counts from comes first.
        let alone = Snapshot::from_vec([snap.all()[start as usize + 8..start as usize + 12].to_vec(), vec![0xFF; 60], snap.all()[start as usize..].to_vec()].concat());
        let input = Input { env: Env { snap: &alone, ..input.env }, here: Some(64), ..input };
        let l = &links::at(&input, 0)[0];
        assert_eq!((&*l.say, l.from.clone()), ("\"read_all\"", links::From::Place));
        assert!(l.sure < links::CERTAIN);
    }
}

/// Lists, whose entries sit inside of larger things, and that may be broken on purpose.
#[test]
fn hostile_data_ends_every_walk() {
    let types = Types { libs: vec![win32::lib(8), recognise::lib(8)] };
    let mut d = vec![0u8; 0x4000];
    let mut put = |at: usize, v: u64| d[at..at + 8].copy_from_slice(&v.to_le_bytes());
    // An entry that is its own neighbour, and a ring that leaves out the head.
    put(0x100, 0x100);
    put(0x108, 0x100);
    for (at, next, prev) in [(0x200u64, 0x300, 0x400), (0x300, 0x400, 0x200), (0x400, 0x300, 0x300)] {
        put(at as usize, next);
        put(at as usize + 8, prev);
    }
    // Four billion functions and names, in tables that lie on top of the directory.
    let dir = 0x1000;
    let export: [u32; 10] = [0, 0, 0, 0x1000, 1, u32::MAX, u32::MAX, 0x1000, 0x1000, 0x1000];
    d[dir..dir + 40].copy_from_slice(&export.map(u32::to_le_bytes).concat());
    // Offsets that all lead to themselves.
    for i in 0..256 {
        d[0x2000 + i * 4..0x2004 + i * 4].copy_from_slice(&(0x2000 + i as u32 * 4).to_le_bytes());
    }
    let snap = Snapshot::from_vec(d.clone());
    let mark = |at: u64, ty: &str| {
        let ty = parse::expr(ty, &types).unwrap();
        Mark { range: at..at + types.size_of(&ty), ty, name: "m".into(), origin: Origin::User, confidence: 1.0, why: String::new() }
    };
    let list = "LIST_ENTRY(LDR_DATA_TABLE_ENTRY, InLoadOrderLinks)";
    let marks = Marks::new(vec![mark(0x100, list), mark(0x200, list), mark(dir as u64, "IMAGE_EXPORT_DIRECTORY"), mark(0x3000, "RVA(char[])[64]")]);
    let image = Image::live(Arch::X64, 0, None, vec![Section { size: 0x4000, vsize: 0x4000, read: true, ..Default::default() }], vec![]);
    for image in [None, Some(&image)] {
        let input = Input { env: Env { snap: &snap, types: &types, image, big_endian: false }, marks: &marks, here: Some(u64::MAX) };
        let start = std::time::Instant::now();
        for pos in 0..snap.len() + 8 {
            for l in links::at(&input, pos) {
                assert!(l.target.is_none_or(|t| t < snap.len()));
                assert!(l.count.is_none_or(|c| c.1 <= snap.len()));
            }
        }
        for pos in (0..snap.len()).step_by(16) {
            if let Some(t) = links::table(&input, pos) {
                assert!(t.range.end <= snap.len());
                t.row(&input, t.count - 1);
                assert_eq!(t.row(&input, t.count), None);
            }
        }
        links::within(&input, 0..u64::MAX);
        links::into(&input, 0..snap.len(), &Token::default());
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
    // The headers of a module cut at every place, and with bytes changed at random.
    let whole = std::fs::read(system_files(400).into_iter().find(|p| p.metadata().unwrap().len() < 60_000 && p.extension().unwrap() == "dll").unwrap()).unwrap();
    let mut r = Random(9);
    (0..300).map(|i| (i, r.next())).collect::<Vec<_>>().into_par_iter().for_each(|(i, seed)| {
        let mut r = Random(seed);
        let mut b = whole.clone();
        b[..0x400].fill(0);
        if i % 3 == 0 {
            b.truncate(r.next() as usize % b.len());
        }
        for _ in 0..i * 4 {
            let at = r.next() as usize % b.len().max(1);
            if let Some(x) = b.get_mut(at) {
                *x = [0, 0xFF, r.next() as u8][i % 3];
            }
        }
        let f = File::new(b);
        for pos in (0..f.snap.len()).step_by(97) {
            links::at(&f.input(), pos);
        }
    });
}

/// How long it takes, where it matters: ntdll with everything known about it.
#[test]
fn quick_enough() {
    let path = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32/ntdll.dll");
    // As it is, without headers, and with a mark of the user around everything.
    for (wiped, around) in [(false, false), (true, false), (false, true)] {
        let mut data = std::fs::read(&path).unwrap();
        if wiped {
            data[..0x1000].fill(0);
        }
        let mut f = File::new(data);
        if around {
            let ty = parse::expr(&format!("BYTE[{}]", f.snap.len()), &f.types).unwrap();
            let whole = Mark { range: 0..f.snap.len(), ty, name: "mine".into(), origin: Origin::User, confidence: 1.0, why: String::new() };
            f.marks = Marks::new(f.marks.all().iter().cloned().chain([whole]).collect());
        }
        let input = f.input();
        // The best of three, so that this measures the work and not what else the machine does.
        let best = |work: &dyn Fn()| {
            let once = |_| {
                let start = std::time::Instant::now();
                work();
                start.elapsed()
            };
            (0..3).map(once).min().unwrap()
        };
        // Another program can keep the machine busy for seconds, so a bad result is measured again later.
        // Work that has become slower stays slow.
        let measure = || {
            let mut r = Random(5);
            let mut times: Vec<_> = (0..40_000)
                .map(|_| {
                    let pos = r.next() % f.snap.len();
                    best(&|| _ = std::hint::black_box(links::at(&input, pos)))
                })
                .collect();
            times.sort();
            let mut screens: Vec<_> = (0..2000)
                .map(|_| {
                    let pos = r.next() % f.snap.len() & !15;
                    best(&|| _ = std::hint::black_box(links::within(&input, pos..pos + 48 * 16)))
                })
                .collect();
            screens.sort();
            let image = f.image.as_ref().unwrap();
            let name = image.resolve("NtClose").or(image.symbols.iter().find(|s| s.name == "NtClose").and_then(|s| image.va_to_offset(s.va))).unwrap();
            let mut whole: Vec<_> = (0..5)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let n = links::into(&input, name..name + 1, &Token::default()).len();
                    (start.elapsed(), n)
                })
                .collect();
            whole.sort();
            println!("wiped {wiped}, all marked {around}: at {:?} median, {:?} for 99 of 100, {:?} at most; a screen {:?}, {:?}, {:?}; into {:?}", times[20_000], times[39_600], times[39_999], screens[1000], screens[1980], screens[1999], whole[2]);
            assert!(whole[2].1 > 0, "the export table leads to NtClose");
            [(times[39_600], 300), (screens[1980], 1000), (whole[2].0, 200_000)]
        };
        let good = |limits: &[(std::time::Duration, u128); 3]| limits.iter().all(|(t, max)| t.as_micros() < *max);
        let mut result = measure();
        for _ in 0..4 {
            if good(&result) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
            result = measure();
        }
        assert!(good(&result), "too slow: {result:?}");
    }
}

/// What leads to a name, a function and a library: tables, descriptors and lists.
#[test]
fn what_leads_here() {
    let path = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32/kernel32.dll");
    let f = File::new(std::fs::read(path).unwrap());
    let input = f.input();
    let mark = |name: &str| f.marks.all().iter().find(|m| m.name == name).unwrap().range.clone();
    let names = mark("Export name table");
    let into = |to: Range<u64>| links::into(&input, to, &Token::default());
    let text = links::at(&input, names.start + 20)[0].target.unwrap();
    assert_eq!(into(text..text + 1).iter().map(|l| l.at.start).collect::<Vec<_>>(), [names.start + 20]);
    let dir = mark("Export directory").start;
    let to_names = into(names.start..names.start + 1);
    assert_eq!(to_names.iter().map(|l| (l.at.start, l.why.as_str())).collect::<Vec<_>>(), [(dir + 32, "Export directory.AddressOfNames")]);
    // Every certain link is found from its other end.
    let mut r = Random(4);
    let all = links::within(&input, 0..f.snap.len());
    for _ in 0..60 {
        let at = &all[r.next() as usize % all.len()];
        let l = &links::at(&input, at.start)[0];
        let Some(t) = l.target else { continue };
        let back = into(t..t + 1);
        // Pointers and code are for `xref`, and entries of relocations say nothing new.
        let others = matches!(l.from, links::From::Place | links::From::Anchor(Anchor::Address));
        assert!(back.iter().any(|b| b.at == *at) || others, "{l:?}");
    }
    println!("{} certain links in kernel32.dll", all.len());
}

/// Files that are no modules, of all kinds, must not be taken for one.
#[test]
#[ignore = "reads thousands of files of Windows"]
fn other_files_are_no_modules() {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap());
    let dirs = ["System32", "SysWOW64", "Fonts", "Installer", "INF", "System32/drivers", "Globalization/Sorting", "System32/en-US", "SystemResources"];
    let files: Vec<PathBuf> = dirs.iter().flat_map(|d| std::fs::read_dir(root.join(d)).into_iter().flatten().flatten().map(|e| e.path())).filter(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() < 256 << 20)).collect();
    let taken: Vec<_> = files
        .par_iter()
        .filter_map(|p| {
            let d = std::fs::read(p).ok().filter(|d| !d.starts_with(b"MZ") && !d.starts_with(b"\x7FELF") && !d.is_empty())?;
            Some(image::parse(&d).filter(|i| i.format == links::bases::FORMAT).map(|i| format!("{}: {:?}", p.display(), i.modules)))
        })
        .collect();
    let wrong: Vec<_> = taken.iter().flatten().collect();
    println!("{} files, {} taken for a module: {wrong:#?}", taken.len(), wrong.len());
    // The largest that is searched at all.
    let mut r = Random(1);
    let big: Vec<u8> = (0..32 << 20).flat_map(|_| r.next().to_le_bytes()).collect();
    let start = std::time::Instant::now();
    assert!(image::parse(&big).is_none());
    println!("{} MB of noise in {:?}", big.len() >> 20, start.elapsed());
    assert!(wrong.is_empty());
}

/// The targets that the types of Windows give, tried on real files: every offset in a structure
/// that the format names has to lead somewhere, and most to something that can be told.
#[test]
fn targets_of_structures_exist() {
    use std::collections::BTreeMap;
    let all: Vec<BTreeMap<String, [usize; 3]>> = system_files(200)
        .par_iter()
        .filter_map(|p| {
            let f = File::new(std::fs::read(p).ok()?);
            let input = f.input();
            let mut out: BTreeMap<String, [usize; 3]> = BTreeMap::new();
            for m in f.marks.all().iter().filter(|m| m.origin == Origin::Known) {
                let mut pos = m.range.start;
                // A few elements tell as much as all.
                while pos < m.range.end.min(m.range.start + 2048) {
                    let Some(p) = read::place(&f.types, &m.ty, m.range.start, pos) else { break };
                    pos = p.range.end.max(pos + 1);
                    let offset = matches!(f.types.strip(&p.ty), Type::Offset(..));
                    let raw = f.snap.slice(p.range.clone()).iter().any(|&b| b != 0);
                    if !offset || !raw {
                        continue;
                    }
                    let Some(l) = read::lead(&input.env, &p) else { continue };
                    let owner = p.owners.last().map_or("", |o| &*o.0);
                    let field = p.path.rsplit('.').next().unwrap().split('[').next().unwrap();
                    let e = out.entry(format!("{owner}.{field}: {}", read::name(&p.ty))).or_default();
                    e[0] += 1;
                    e[1] += l.target.is_none() as usize;
                    e[2] += l.say.is_empty() as usize;
                }
            }
            Some(out)
        })
        .collect();
    let mut sum: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for (k, v) in all.into_iter().flatten() {
        let e = sum.entry(k).or_default();
        (0..3).for_each(|i| e[i] += v[i]);
    }
    let (n, lost) = sum.values().fold((0, 0), |a, v| (a.0 + v[0], a.1 + v[1]));
    println!("{n} offsets in {} fields, {lost} lead nowhere", sum.len());
    // Handles and indexes that only exist once a program runs.
    let in_memory = |k: &str| ["ModuleHandleRVA", "AddressOfIndex"].iter().any(|f| k.contains(f));
    let bad: Vec<_> = sum.iter().filter(|(k, v)| !in_memory(k) && (v[1] + v[2]) * 200 > v[0]).collect();
    assert!(bad.is_empty(), "{bad:?}");
}
