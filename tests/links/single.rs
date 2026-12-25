//! What is said about one place, wherever the same question is asked: at the cursor, by the marks
//! on screen, by the table, by the insights and from the other end.
use super::*;
use hexed::{
    core::jobs::Job,
    re::{
        disasm::{self, Mode},
        know,
        links::{CERTAIN, From, Link, bases, module},
    },
};

fn windows(name: &str) -> Vec<u8> {
    std::fs::read(PathBuf::from(std::env::var("SystemRoot").unwrap()).join(name)).unwrap()
}

fn mark(types: &Types, at: u64, ty: &str) -> Mark {
    let ty = parse::expr(ty, types).unwrap();
    Mark { range: at..at + types.size_of(&ty), ty, name: "m".into(), origin: Origin::User, confidence: 1.0, why: String::new() }
}

fn first(input: &Input, at: u64) -> Link {
    links::at(input, at).into_iter().next().unwrap_or_else(|| panic!("nothing at {at:X}"))
}

fn insights(f: &File, marks: &Marks, cursor: u64) -> Vec<smart::Insight> {
    let image = f.image.as_ref();
    smart::live(&smart::Input { snap: &f.snap, image, model: None, cursor, selection: None, little_endian: true, arch: image.unwrap().arch, known: Some((&f.types, marks)) })
}

fn u32_at(f: &File, at: u64) -> u64 {
    u32::from_le_bytes(f.snap.slice(at..at + 4).as_ref().try_into().unwrap()) as u64
}

/// Imports without a name of their own.
fn by_number(s: &image::Symbol) -> bool {
    s.name.starts_with("ORDINAL")
}

/// Bytes in front of the first module of a program.
const FRONT: u64 = 0x5000;

/// The memory of a program with these modules in it, one behind the other in the file.
fn program(modules: &[(&[u8], u64)], headers: bool) -> File {
    let mut data = vec![7u8; FRONT as usize];
    let mut sections = vec![Section { size: FRONT, va: 0x20_0000, vsize: FRONT, read: true, write: true, ..Default::default() }];
    let mut arch = Arch::Other;
    for &(bytes, base) in modules {
        let image = image::parse(bytes).unwrap();
        arch = image.arch;
        let mut m = mapped(bytes, &image, base);
        m.resize(m.len().next_multiple_of(0x1000), 0);
        if !headers {
            m[..image.sections[0].size as usize].fill(0);
        }
        for (i, s) in image.sections.iter().enumerate() {
            let start = s.va - image.base;
            let end = image.sections.get(i + 1).map_or(m.len() as u64, |n| n.va - image.base);
            sections.push(Section { offset: data.len() as u64 + start, size: end - start, va: base + start, vsize: end - start, read: true, exec: s.exec, ..Default::default() });
        }
        data.extend(m);
    }
    let live = Image::live(arch, modules[0].1, None, sections, vec![]);
    let ptr = arch.ptr_size() as u8;
    let types = Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] };
    let mut f = File { snap: Snapshot::from_vec(data), image: Some(Arc::new(live)), types, marks: Marks::default() };
    f.marks = Marks::new(recognise::survey(&f.input().env, &Token::default()));
    f
}

/// Structures with padding, in which every word leads to its own text.
#[test]
fn nothing_ends_at_a_hole() {
    for (ptr, arch) in [(8u8, Arch::X64), (4, Arch::X86)] {
        let types = Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] };
        let image = Image::live(arch, 0, None, vec![Section { size: 0x3000, vsize: 0x3000, va: 0x10_0000, read: true, ..Default::default() }], vec![]);
        for (ty, least) in [("UNICODE_STRING", 1), ("LDR_DATA_TABLE_ENTRY", 15), ("PEB", 100), ("OBJECT_ATTRIBUTES", 3)] {
            let mut d = vec![0u8; 0x3000];
            let all = 0x100..0x100 + types.size_of(&parse::expr(ty, &types).unwrap());
            let words = || all.clone().step_by(ptr as usize);
            for (k, at) in words().enumerate() {
                d[at as usize..at as usize + ptr as usize].copy_from_slice(&(0x10_2000 + k as u64 % 64 * 8).to_le_bytes()[..ptr as usize]);
            }
            for k in 0..64 {
                d[0x2000 + k * 8..0x2008 + k * 8].copy_from_slice(format!("text{k:03}\0").as_bytes());
            }
            let snap = Snapshot::from_vec(d);
            let marks = Marks::new(vec![mark(&types, 0x100, ty)]);
            let input = Input { env: Env { snap: &snap, types: &types, image: Some(&image), big_endian: false }, marks: &marks, here: None };
            let mut certain: Vec<Link> = words().filter_map(|p| links::at(&input, p).into_iter().next()).filter(|l| l.sure >= CERTAIN && l.target.is_some()).collect();
            certain.dedup();
            assert!(certain.len() >= least, "{ty} has {}", certain.len());
            assert_eq!(links::within(&input, all.clone()), certain.iter().map(|l| l.at.clone()).collect::<Vec<_>>(), "{ptr} {ty}");
            for l in certain {
                let t = l.target.unwrap();
                assert!(links::into(&input, t..t + 1, &Token::default()).iter().any(|b| b.at == l.at), "{ptr} {ty}: {l:?}");
            }
        }
    }
}

/// The marks on screen and the word at the cursor are of one mind about all kinds of places.
#[test]
fn marked_is_what_is_certain() {
    for name in ["System32/kernel32.dll", "System32/ntdll.dll", "SysWOW64/user32.dll", "System32/msvcp140.dll"] {
        let f = File::new(windows(name));
        let input = f.input();
        let marked = links::within(&input, 0..f.snap.len());
        let mut r = Random(5);
        for k in 0..20_000 {
            // Half of them where something is marked.
            let pos = if k % 2 == 0 { r.next() % f.snap.len() } else { marked[r.next() as usize % marked.len()].start };
            let said = links::at(&input, pos).into_iter().next().filter(|l| l.sure >= CERTAIN && l.target.is_some()).map(|l| l.at);
            let i = marked.partition_point(|m| m.end <= pos);
            assert_eq!(said, marked.get(i).filter(|m| m.contains(&pos)).cloned(), "{name} at {pos:X}: {:X?}", links::at(&input, pos));
        }
        // A part of it is marked as the whole is.
        for _ in 0..400 {
            let from = r.next() % f.snap.len();
            let part = links::within(&input, from..from + 0x300);
            let inside = |m: &&Range<u64>| m.start >= from + 16 && m.end <= (from + 0x300).min(f.snap.len()) - 16;
            assert_eq!(part.iter().filter(inside).collect::<Vec<_>>(), marked.iter().filter(inside).collect::<Vec<_>>(), "{name} from {from:X}");
        }
    }
}

/// The list of modules, over both pointers of its entries.
#[test]
fn lists() {
    for (ptr, arch) in [(8u8, Arch::X64), (4, Arch::X86)] {
        let types = Types { libs: vec![win32::lib(ptr), recognise::lib(ptr)] };
        let (base, w) = (0x10_0000u64, ptr as u64);
        let field = |ty: &str, name: &str| {
            let ty = parse::expr(ty, &types).unwrap();
            (0..types.size_of(&ty)).find(|&o| read::place(&types, &ty, 0, o).is_some_and(|p| p.path == name)).unwrap()
        };
        let head = 0x100 + field("PEB_LDR_DATA", "InLoadOrderModuleList.Flink");
        let ring = [head, 0x1000, 0x1400, 0x1800];
        let mut d = vec![0u8; 0x3000];
        let mut put = |at: u64, v: u64| d[at as usize..(at + w) as usize].copy_from_slice(&v.to_le_bytes()[..w as usize]);
        for i in 0..4 {
            put(ring[i], base + ring[(i + 1) % 4]);
            put(ring[i] + w, base + ring[(i + 3) % 4]);
        }
        let snap = Snapshot::from_vec(d);
        let image = Image::live(arch, 0, None, vec![Section { size: 0x3000, vsize: 0x3000, va: base, read: true, ..Default::default() }], vec![]);
        let marks = Marks::new([(0x100, "PEB_LDR_DATA")].into_iter().chain(ring[1..].iter().map(|&at| (at, "LDR_DATA_TABLE_ENTRY"))).map(|(at, ty)| mark(&types, at, ty)).collect());
        let input = Input { env: Env { snap: &snap, types: &types, image: Some(&image), big_endian: false }, marks: &marks, here: None };
        let go = |at: u64| first(&input, at);
        assert_eq!(go(head).say, "3 × LDR_DATA_TABLE_ENTRY");
        for i in 0..4 {
            let (next, last) = (go(ring[i]), go(ring[i] + w));
            assert_eq!((next.target, last.target), (Some(ring[(i + 1) % 4]), Some(ring[(i + 3) % 4])), "{ptr} {i}");
            assert_eq!((next.at.end, last.at.start), (ring[i] + w, ring[i] + w));
            assert_eq!([next, last].map(|l| l.say == "back to the head of the list"), [i == 3, i == 1], "{ptr} {i}");
            // Whatever is asked for, the rows are the modules in their order.
            let t = links::table(&input, ring[i] + w).unwrap();
            assert_eq!((t.say(), t.ty()), ("3 × LDR_DATA_TABLE_ENTRY".into(), None));
            assert_eq!((0..t.count).map(|k| t.row(&input, k).unwrap().at.start).collect::<Vec<_>>(), ring[1..]);
        }
        let to_second: Vec<u64> = links::into(&input, 0x1400..0x1401, &Token::default()).iter().map(|l| l.at.start).collect();
        assert_eq!(to_second, [0x1000, 0x1800 + w]);
    }
}

/// A program behind another one in the same file is read as if it were alone.
#[test]
fn a_program_inside_of_a_file() {
    let (outer, inner) = (windows("System32/kernel32.dll"), windows("System32/version.dll"));
    let start = outer.len() as u64;
    let (both, alone) = (File::new([outer, inner.clone()].concat()), File::new(inner));
    let (a, b) = (alone.input(), both.input());
    let marked = links::within(&a, 0..alone.snap.len());
    assert!(marked.len() > 500);
    assert_eq!(links::within(&b, start..both.snap.len()), marked.iter().map(|m| m.start + start..m.end + start).collect::<Vec<_>>());
    for m in marked {
        let (one, two) = (first(&a, m.start), first(&b, m.start + start));
        // Places without an address say where they are in the file.
        assert_eq!((one.target.map(|t| t + start), one.sure), (two.target, two.sure), "at {:X}: {one:?} {two:?}", m.start);
    }
    // And the one around it is not disturbed.
    assert_eq!(module::base(&b.env, 0x1000), both.image.as_ref().map(|i| i.base));
}

/// A number that leads to an array of offsets says so, whether the format knows the array or only
/// its values tell, and even if the user said that it is a plain number.
#[test]
fn an_offset_of_a_table() {
    let f = File::new(windows("System32/kernel32.dll"));
    let dir = f.marks.all().iter().find(|m| m.name == "Export directory").unwrap().range.start;
    let theirs = parse::c("Yours", "struct mine { hex32 a, b, c, d, e; DWORD many, names; DWORD functions; DWORD list; };", 8, &f.types).unwrap();
    let types = Types { libs: [vec![Arc::new(theirs)], f.types.libs.clone()].concat() };
    let env = Env { types: &types, ..f.input().env };
    for marks in [Marks::default(), Marks::new(vec![mark(&types, dir, "mine")])] {
        let input = Input { env, marks: &marks, here: None };
        let l = first(&input, dir + 32);
        assert_eq!(l.count, Some((dir + 24..dir + 28, links::table(&input, l.target.unwrap()).unwrap().count)));
        assert_eq!(l.say, format!("{} names", l.count.unwrap().1));
        assert!(l.sure < CERTAIN && links::within(&input, dir + 32..dir + 36).is_empty(), "a number alone proves nothing");
        assert!(read::name(&l.ty.unwrap()).starts_with("RVA(RVA(char[])["));
    }
    // Without any format: how many, where the table is, the table, and its texts.
    let mut d = vec![0u8; 0x4000];
    let n = 200u32;
    let mut put = |at: u32, v: u32| d[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
    put(0x100, n);
    put(0x104, 0x1000);
    (0..n).for_each(|i| put(0x1000 + i * 4, 0x2000 + i * 8));
    (0..n).for_each(|i| d[0x2000 + i as usize * 8..][..8].copy_from_slice(format!("name{i:03}\0").as_bytes()));
    let snap = Snapshot::from_vec(d);
    let section = Section { size: 0x4000, vsize: 0x4000, va: 0x18_0000, read: true, ..Default::default() };
    let mut image = Image::live(Arch::X64, 0x18_0000, None, vec![section], vec![]);
    image.modules = vec![image::Module { name: "game.exe".into(), range: 0x18_0000..0x18_4000, why: String::new() }];
    let marks = Marks::default();
    let input = Input { env: Env { snap: &snap, types: &f.types, image: Some(&image), big_endian: false }, marks: &marks, here: None };
    let l = first(&input, 0x104);
    assert_eq!((l.target, &*l.say, l.count), (Some(0x1000), "200 offsets to strings", Some((0x100..0x104, 200))));
    assert_eq!(l.ty.map(|t| read::name(&t)).as_deref(), Some("RVA(RVA(char[])[200])"));
}

/// Every import by name, at the cursor, in the table, in the insights and from its name.
#[test]
fn imports_have_one_name() {
    let mut r = Random(8);
    for name in ["System32/notepad.exe", "System32/kernel32.dll", "SysWOW64/kernel32.dll", "SysWOW64/shell32.dll"] {
        let f = File::new(windows(name));
        let input = f.input();
        let image = f.image.as_ref().unwrap();
        let w = image.arch.ptr_size() as u64;
        let imports: Vec<_> = image.symbols.iter().filter(|s| s.kind == image::SymbolKind::Import && !by_number(s)).filter_map(|s| Some((image.va_to_offset(s.va)?, s))).collect();
        assert!(imports.len() > 100);
        for (at, s) in imports {
            let Some(t) = links::table(&input, at).filter(|t| t.why.contains("import directory")) else { continue };
            let row = &t.row(&input, (at - t.range.start) / w).unwrap().cells[0];
            // What it is called is known from elsewhere, but it does not lead there.
            if row.text.starts_with("ordinal ") {
                assert_eq!(links::at(&input, at), []);
                continue;
            }
            let l = first(&input, at);
            assert_eq!((l.say.as_str(), l.sure, l.at.clone()), (format!("\"{}\"", s.name).as_str(), 1.0, at..at + w), "{name}");
            assert_eq!(row.text, s.name);
            assert_eq!(links::within(&input, at..at + w), [at..at + w]);
            if r.next() % 64 == 0 {
                assert!(insights(&f, &f.marks, at).iter().any(|i| i.title.contains(&s.name)), "{name}: {} is not in the insights", s.name);
                let t = l.target.unwrap();
                assert!(links::into(&input, t..t + 1, &Token::default()).iter().any(|b| b.at == l.at));
            }
        }
    }
}

/// Two modules in one program: what the second imports counts from the second. Once the loader has
/// been there, the slots hold addresses.
#[test]
fn imports_of_the_second_module() {
    for (dir, bases) in [("System32", [0x7FF6_0000_0000u64, 0x7FFA_0000_0000]), ("SysWOW64", [0x40_0000, 0x7500_0000])] {
        let (one, two) = (windows(&format!("{dir}/notepad.exe")), windows(&format!("{dir}/user32.dll")));
        let f = program(&[(&one, bases[0]), (&two, bases[1])], true);
        let (input, image, alone) = (f.input(), f.image.as_ref().unwrap(), image::parse(&two).unwrap());
        let w = alone.arch.ptr_size() as u64;
        let mut n = 0;
        for s in alone.symbols.iter().filter(|s| s.kind == image::SymbolKind::Import && !by_number(s)) {
            let Some(at) = image.va_to_offset(s.va - alone.base + bases[1]) else { continue };
            // Slots of functions that are only loaded when they are needed hold addresses.
            if links::table(&input, at).is_some_and(|t| t.why.contains("import directory")) {
                assert_eq!(first(&input, at).say, format!("\"{}\"", s.name));
                n += 1;
            }
        }
        assert!(n > 500, "{n}");
        let descriptor = directories(&two)[1].0 + bases[1];
        let l = first(&input, image.va_to_offset(descriptor).unwrap());
        assert!(l.say.contains(" functions of ") && l.sure == 1.0, "{l:?}");
        // What the loader does to the first slots.
        let slot = image.va_to_offset(bases[1] + u32_at(&f, image.va_to_offset(descriptor + 16).unwrap())).unwrap();
        let mut d = f.snap.all().into_owned();
        let function = image.entry.unwrap_or(bases[0] + 0x1000);
        (0..4).for_each(|i| d[(slot + i * w) as usize..(slot + i * w + w) as usize].copy_from_slice(&function.to_le_bytes()[..w as usize]));
        let snap = Snapshot::from_vec(d);
        let l = first(&Input { env: Env { snap: &snap, ..input.env }, ..input }, slot);
        assert_eq!((l.from, l.target), (From::Anchor(Anchor::Address), image.va_to_offset(function)));
    }
}

/// An export that another library has leads to a text, and the table and the cursor say the same.
#[test]
fn exports_of_another_library() {
    for name in ["System32/kernel32.dll", "SysWOW64/advapi32.dll"] {
        let f = File::new(windows(name));
        let input = f.input();
        let table = f.marks.all().iter().find(|m| m.name == "Export address table").unwrap().range.clone();
        let t = links::table(&input, table.start).unwrap();
        let mut others = 0;
        for i in 0..t.count {
            let l = links::at(&input, table.start + i * 4).into_iter().next();
            let cell = &t.row(&input, i).unwrap().cells[2];
            assert_eq!((l.as_ref().and_then(|l| l.target), l.map_or(String::new(), |l| l.say)), (cell.target, cell.text.clone()), "{name} {i}");
            others += (cell.text.starts_with('"') && cell.text.contains('.')) as usize;
        }
        assert!(others > 50, "{others}");
    }
}

/// Places in the file of a module lead to where the loader put them.
#[test]
fn places_of_the_file_in_memory() {
    for name in ["System32/kernel32.dll", "SysWOW64/shell32.dll"] {
        let data = windows(name);
        let truth = image::parse(&data).unwrap();
        let base = if truth.arch == Arch::X64 { 0x7FF6_1230_0000 } else { 0x6A3_0000 };
        let f = program(&[(&data, base)], true);
        let headers = f.marks.all().iter().filter(|m| read::name(&m.ty).contains("IMAGE_SECTION_HEADER")).map(|m| m.range.clone()).reduce(|a, b| a.start.min(b.start)..a.end.max(b.end)).unwrap();
        let mut n = 0;
        for (i, s) in truth.sections.iter().filter(|s| s.name != "headers").enumerate() {
            let l = links::at(&f.input(), headers.start + i as u64 * 40 + 20).into_iter().next();
            if s.size > 0 {
                assert_eq!(l.unwrap().target, Some(FRONT + s.va - truth.base), "{name} {}", s.name);
                n += 1;
            }
        }
        assert!(n >= 4);
    }
}

/// The headers of a module in memory say where its tables are, whatever they are in the file.
#[test]
fn tables_of_a_module_in_memory() {
    let mut files = system_files(60);
    files.extend(["kernel32.dll", "shell32.dll"].map(|n| PathBuf::from(std::env::var("SystemRoot").unwrap()).join("SysWOW64").join(n)));
    files.par_iter().for_each(|p| {
        let data = std::fs::read(p).unwrap();
        let Some(truth) = image::parse(&data).filter(|i| i.arch.is_x86()) else { return };
        let f = program(&[(&data, truth.base)], true);
        let dirs = directories(&data);
        for (name, i) in [("Export directory", 0), ("Import directory", 1), ("Function table", 3), ("TLS directory", 9), ("Load configuration", 10)] {
            for m in f.marks.all().iter().filter(|m| m.name == name) {
                assert_eq!(m.range.start, dirs[i].0 + FRONT, "{}: {name}", p.display());
            }
        }
    });
}

/// Sections of 32-bit programs may start 64 KB from each other, and what lies between cannot be read. The
/// document leaves that out, so nothing in there is as far from the start as its address says.
#[test]
fn a_module_with_gaps_in_memory() {
    for (name, apart) in [("SysWOW64/kernel32.dll", true), ("System32/kernel32.dll", false)] {
        let file = windows(name);
        let truth = image::parse(&file).unwrap();
        assert_eq!(truth.sections[1].va - truth.base > 0x1000, apart, "{name}");
        let (all, mut data, mut sections) = (mapped(&file, &truth, truth.base), vec![7u8; 0x1000], vec![]);
        for s in &truth.sections {
            let (rva, size) = ((s.va - truth.base) as usize, (s.vsize as usize).next_multiple_of(0x1000));
            sections.push(Section { name: "KERNEL32.DLL".into(), offset: data.len() as u64, size: size as u64, va: s.va, vsize: size as u64, read: true, exec: s.exec, ..Default::default() });
            data.extend(&all[rva..(rva + size).min(all.len())]);
            data.resize(data.len().next_multiple_of(0x1000), 0);
        }
        // Beside it the file itself, which nobody has mapped.
        let kept = truth.base + 0x1000_0000;
        let len = file.len().next_multiple_of(0x1000) as u64;
        sections.push(Section { name: "memory".into(), offset: data.len() as u64, size: len, va: kept, vsize: len, read: true, ..Default::default() });
        data.extend(&file);
        data.resize(data.len().next_multiple_of(0x1000), 0);
        let image = Image::live(truth.arch, 0, None, sections.clone(), vec![]);
        let (snap, types) = (Snapshot::from_vec(data), Types::default());
        let env = Env { snap: &snap, types: &types, image: Some(&image), big_endian: false };
        for s in &sections[..sections.len() - 1] {
            assert_eq!(module::of(&env, s.va + s.vsize - 1).map(|m| m.range.start), Some(truth.base), "{name} at {:X}", s.va);
        }
        assert_eq!(module::of(&env, kept + 0x2000), None, "{name}");
    }
}

/// Which directories are found once the headers are gone.
#[test]
fn directories_without_headers() {
    let all: Vec<[[usize; 2]; 4]> = system_files(240)
        .par_iter()
        .filter_map(|p| {
            let data = std::fs::read(p).ok()?;
            let truth = image::parse(&data).filter(|i| i.arch.is_x86())?;
            let f = program(&[(&data, truth.base)], false);
            let dirs = directories(&data);
            let found = bases::find(&f.input().env, truth.base + 0x1000, &Token::default()).map_or(vec![], |m| m.1);
            let there = |i: usize, name: &str| {
                let d = dirs.get(i).filter(|d| d.0 != 0 && (i != 3 || truth.arch == Arch::X64))?;
                Some([1, found.iter().any(|r| r.name == name && r.range.start == d.0 + FRONT) as usize])
            };
            Some([(0, "Export directory"), (1, "Import directory"), (2, "Resource directory"), (3, "Exception directory")].map(|(i, n)| there(i, n).unwrap_or_default()))
        })
        .collect();
    for (i, name) in ["export", "import", "resource", "exception"].iter().enumerate() {
        let sum = |k: usize| all.iter().map(|a| a[i][k]).sum::<usize>();
        println!("{} modules, {name} directories: {} there, {} found", all.len(), sum(0), sum(1));
        assert!(sum(0) > 50 && sum(1) * 100 >= sum(0) * 94, "{name}");
    }
}

/// The relocations list every address of a file.
#[test]
fn relocated_places_are_addresses() {
    for name in ["SysWOW64/kernel32.dll", "SysWOW64/taskmgr.exe", "System32/user32.dll"] {
        let f = File::new(windows(name));
        let (input, image) = (f.input(), f.image.as_ref().unwrap());
        let list = image.relocated.as_ref().unwrap();
        assert!(list.len() > 100);
        let mut r = Random(2);
        for _ in 0..2000 {
            let at = image.va_to_offset(list[r.next() as usize % list.len()]).unwrap();
            let l = first(&input, at);
            assert!(l.sure >= CERTAIN && l.from == From::Anchor(Anchor::Address), "{name} {at:X}: {l:?}");
        }
        // Nothing else is one. What a type says is no guess.
        for m in links::within(&input, 0..f.snap.len()) {
            let l = first(&input, m.start);
            if l.from == From::Anchor(Anchor::Address) && !f.marks.at(m.start).iter().any(|m| m.origin == Origin::Known) {
                assert_eq!(image.offset_to_va(m.start).and_then(|va| image.relocates(va)), Some(true), "{name}: {l:?}");
            }
        }
    }
}

/// Calls count from the end of the instruction, relocations from their page, and handlers of
/// exceptions from the module.
#[test]
fn hops_that_no_plain_field_makes() {
    let f = File::new(windows("System32/kernel32.dll"));
    let (input, image) = (f.input(), f.image.as_ref().unwrap());
    let starts: Vec<u64> = image.named_from(0).filter(|&va| image.section_of(va).is_some_and(|s| s.exec)).filter_map(|va| image.va_to_offset(va)).collect();
    let mut calls = 0;
    for &s in starts.iter().step_by(starts.len() / 300) {
        for i in disasm::disassemble(&f.snap, Some(image), Mode { arch: Arch::X64, thumb: false }, s, 12) {
            if f.snap.slice(i.offset..i.offset + 1)[0] == 0xE8 && i.len == 5 {
                let l = first(&input, i.offset + 1 + calls % 4);
                assert_eq!((l.at, l.target), (i.offset + 1..i.offset + 5, i.target.and_then(|t| image.va_to_offset(t))));
                calls += 1;
            }
        }
    }
    assert!(calls > 30, "{calls}");
    let block = f.marks.all().iter().find(|m| m.name.starts_with("Relocations for page")).unwrap().range.start;
    let entry = u32_at(&f, block + 8) & 0xFFFF;
    let l = first(&input, block + 9);
    assert_eq!((l.at.clone(), l.target), (block + 8..block + 10, image.va_to_offset(image.base + u32_at(&f, block) + (entry & 0xFFF))));
    assert!(l.say.starts_with("the address of "), "{l:?}");
    let handlers: Vec<&Mark> = f.marks.all().iter().filter(|m| m.name == "Exception handler").collect();
    assert!(handlers.len() > 100);
    for m in handlers {
        assert_eq!(first(&input, m.range.start).target, image.va_to_offset(image.base + u32_at(&f, m.range.start)));
    }
}

/// The words for what lies there are those of a reverse engineer.
#[test]
fn words() {
    let f = File::new(windows("System32/kernel32.dll"));
    let input = f.input();
    // The place of a field of the load configuration.
    let field = |name: &str| {
        let m = f.marks.all().iter().find(|m| m.name == "Load configuration").unwrap();
        m.range.clone().find(|&p| read::place(&f.types, &m.ty, m.range.start, p).is_some_and(|p| p.path == name)).unwrap()
    };
    let l = first(&input, field("GuardCFFunctionTable"));
    let n = u32_at(&f, field("GuardCFFunctionCount"));
    assert_eq!((l.say, l.count), (format!("{n} functions"), Some((field("GuardCFFunctionCount")..field("GuardCFFunctionCount") + 8, n))));
    assert!(first(&input, field("GuardCFCheckFunctionPointer")).say.starts_with("pointer to "));
    let cookie = first(&input, field("SecurityCookie"));
    let raw = f.snap.slice(cookie.target.unwrap()..cookie.target.unwrap() + 8);
    assert_eq!(cookie.say, format!("0x{:X}", u64::from_le_bytes(raw.as_ref().try_into().unwrap())));
    let imports = f.marks.all().iter().find(|m| m.name.starts_with("Imports from ")).unwrap();
    let library = imports.name.strip_prefix("Imports from ").unwrap();
    for at in [0, 16] {
        let say = first(&input, imports.range.start + at).say;
        assert!(say.ends_with(&format!(" of {library}")) && say.contains(" function"), "{say}");
    }
    // Base classes, over the run time type information of C++.
    let f = File::new(windows("System32/msvcp140.dll"));
    let classes = f.marks.all().iter().filter(|m| read::name(&m.ty).contains("RTTIClassHierarchyDescriptor"));
    let mut seen = 0;
    for m in classes {
        let (n, l) = (u32_at(&f, m.range.start + 8), first(&f.input(), m.range.start + 12));
        assert_eq!(l.say, format!("{n} base class{}", if n == 1 { "" } else { "es" }));
        seen += 1;
    }
    assert!(seen > 20, "{seen}");
}

/// What the user says about bytes stands, whatever their values look like.
#[test]
fn the_user_wins() {
    let mut data = windows("System32/kernel32.dll");
    let known = File::new(data.clone());
    let names = known.marks.all().iter().find(|m| m.name == "Export name table").unwrap().range.clone();
    let (n, pos) = ((names.end - names.start) / 4, names.start + 400);
    let headers = known.image.as_ref().unwrap().sections[0].size as usize;
    data[..headers].fill(0);
    let f = File { snap: Snapshot::from_vec(data), ..known };
    let asked = |marks: &Marks| {
        let input = Input { marks, ..f.input() };
        let table = links::table(&input, pos).map(|t| t.count);
        let said = insights(&f, marks, pos).iter().any(|i| i.title.contains(" offsets to ") || i.title.ends_with(" names"));
        (table, said, links::within(&input, pos..pos + 64).len())
    };
    assert_eq!(asked(&Marks::default()), (Some(n), true, 16));
    for ty in ["DWORD", "int", "float"] {
        assert_eq!(asked(&Marks::new(vec![mark(&f.types, names.start, &format!("{ty}[{n}]"))])), (None, false, 0), "{ty}");
    }
    assert_eq!(asked(&Marks::new(vec![mark(&f.types, names.start, &format!("FILEOFFSET(char[])[{n}]"))])), (Some(n), true, 16));
}

/// A table longer than what is walked from one place does not claim to know its size or the numbers
/// of its entries.
#[test]
fn a_table_without_end() {
    let n = 200_000u32;
    let mut d: Vec<u8> = (0..n).flat_map(|i| (n * 4 + i * 8).to_le_bytes()).collect();
    (0..n).for_each(|i| d.extend(format!("n{i:06}\0").as_bytes()));
    let snap = Snapshot::from_vec(d);
    let (types, none) = (Types { libs: vec![win32::lib(8)] }, Marks::default());
    let input = Input { env: Env { snap: &snap, types: &types, image: None, big_endian: false }, marks: &none, here: None };
    let ends = |i: u64| links::table(&input, i * 4).map(|t| (t.before, t.open)).unwrap();
    assert_eq!([ends(1000), ends(100_000), ends(199_000)], [(false, true), (true, true), (true, false)]);
    let l = first(&input, 100_000 * 4);
    assert_eq!((&*l.say, l.why.split(',').next()), ("\"n100000\"", Some("One of a table of offsets to strings")));
}

/// Tools for fonts and character sets write rising numbers and texts, but no offsets to them.
#[test]
fn fonts_and_character_sets_have_no_tables_of_strings() {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap());
    let (types, none) = (Types { libs: vec![win32::lib(8), recognise::lib(8)] }, Marks::default());
    let mut files: Vec<PathBuf> = vec![];
    for (dir, ends) in [("Boot/Fonts", ["ttf", "ttf"]), ("Fonts", ["ttf", "fon"]), ("System32", ["nls", "uce"])] {
        let all = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().map(|e| e.path());
        files.extend(all.filter(|p| p.extension().is_some_and(|e| ends.iter().any(|x| e.eq_ignore_ascii_case(x)))).take(60));
    }
    let wrong: Vec<String> = files
        .par_iter()
        .filter_map(|p| {
            let mut d = std::fs::read(p).ok()?;
            d.truncate(4 << 20);
            let snap = Snapshot::from_vec(d);
            let input = Input { env: Env { snap: &snap, types: &types, image: None, big_endian: false }, marks: &none, here: None };
            let marked = links::within(&input, 0..snap.len());
            let one = marked.first().map(|m| links::table(&input, m.start).map(|t| (t.say(), t.range, t.why)));
            // Fonts do have a few real ones, to the names in them.
            (marked.len() > 32).then(|| format!("{}: {} marked, {one:?}", p.display(), marked.len()))
        })
        .collect();
    println!("{} files, {} with more than a few marks", files.len(), wrong.len());
    assert!(files.len() > 60 && wrong.is_empty(), "{wrong:#?}");
}

/// Files made to keep the search for modules busy, or to fill the memory with what it finds.
#[test]
fn hostile_files_open_in_time() {
    let le = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let again = |row: Vec<u8>, size: usize| row.iter().copied().cycle().take(size).collect::<Vec<u8>>();
    // Every type leads to the same directory of names, all of those to one of languages.
    let n = 400;
    let mut resources = vec![];
    for level in 1..=3u32 {
        resources.extend(le(&[0, 0, 0, n << 16]));
        let to = level * (16 + n * 8) | if level < 3 { 1 << 31 } else { 0 };
        (0..n).for_each(|i| resources.extend(le(&[i + 1, to])));
    }
    resources.extend(le(&[0x2000, 16, 0, 0]));
    resources.resize(0x3800, 0);
    // Many libraries that all provide the same functions.
    let shared = |rows: usize, slots: usize| {
        let mut d = vec![0u8; 0x1000];
        d.extend(b"zzz.dll\0\0\0a_function_with_a_name\0\0");
        d.resize(0x1040, 0);
        let slot = |d: &mut Vec<u8>| (0..slots).for_each(|_| d.extend(0x1008u64.to_le_bytes()));
        slot(&mut d);
        d.extend([0; 8]);
        let second = d.len() as u32;
        slot(&mut d);
        d.extend([0; 8]);
        (0..rows).for_each(|_| d.extend(le(&[0x1040, 0, 0, 0x1000, second])));
        d.resize((d.len() + 20).next_multiple_of(0x200) + 0x200, 0);
        d
    };
    let relocations: Vec<u8> = (1..8000u32).flat_map(|b| [le(&[b << 12, 0x200]), (0..252u16).flat_map(|i| (0xA000 | i * 8).to_le_bytes()).collect()].concat()).collect();
    let intervals = le(&(0..30u32).flat_map(|i| [0x1000 + i * 64, 0x1030 + i * 64, 0x4000 + i * 8]).collect::<Vec<_>>());
    // Whole programs one after the other, and headers alone, each of which claims all that follows.
    let program = windows("System32/kernel32.dll");
    let heads = [again(program[..0x400].to_vec(), 8 << 20), program.clone()].concat();
    let files = [
        ("programs", again(program, 60 << 20)),
        ("headers of programs", heads),
        ("resources that share their directories", resources),
        ("libraries that share their functions", shared(1000, 2000)),
        ("relocations", [shared(1, 20), relocations].concat()),
        ("intervals", again(intervals, 4 << 20)),
        ("export directories", again(le(&[0, 0, 0, 0x5000, 1, 100, 100, 0x6000, 0x7000, 0x8000]), 2 << 20)),
        ("import descriptors", again(le(&[0x5000, 0, 0, 0x6000, 0x7000]), 4 << 20)),
    ];
    for (what, d) in files {
        let start = std::time::Instant::now();
        let image = image::parse(&d);
        let (symbols, programs) = image.map_or((0, 0), |i| (i.symbols.len() + i.programs.iter().map(|p| p.1.symbols.len()).sum::<usize>(), i.programs.len()));
        println!("{what}: {} bytes, {programs} programs, {symbols} symbols, {:?}", d.len(), start.elapsed());
        assert!(symbols * 8 < d.len(), "{what}: {symbols} symbols");
        // Far more than it takes, but far less than it took.
        assert!(start.elapsed().as_secs() < 15, "{what}");
        // As when the document is closed.
        let token = Job::spawn(|| {}, |_| ()).token.clone();
        assert!(token.cancelled());
        let start = std::time::Instant::now();
        let image = image::parse_with(&d, &token);
        // The headers at the start of a file are read in any case.
        assert!(image.is_none_or(|i| i.programs.is_empty() && i.format.starts_with("PE")) && start.elapsed().as_millis() < 1500, "{what}");
    }
}

/// Types in which each level names the one below many times are looked through once.
#[test]
fn deep_unions_are_quick() {
    let mut source = String::from("typedef union U0 { char a; int b; } U0;\n");
    for l in 1..=8 {
        source += &format!("typedef union U{l} {{ {} }} U{l};\n", (0..10).map(|i| format!("U{} f{i};", l - 1)).collect::<String>());
    }
    let known = Types { libs: vec![win32::lib(8)] };
    let lib = parse::c("Yours", &source, 8, &known).unwrap();
    let types = Types { libs: [vec![Arc::new(lib)], known.libs].concat() };
    let snap = Snapshot::from_vec(vec![1; 4096]);
    let marks = Marks::new(vec![mark(&types, 0, "U8")]);
    let input = Input { env: Env { snap: &snap, types: &types, image: None, big_endian: false }, marks: &marks, here: None };
    let start = std::time::Instant::now();
    links::into(&input, 0..16, &Token::default());
    links::within(&input, 0..64);
    assert!(start.elapsed().as_millis() < 1000, "{:?}", start.elapsed());
}

/// Addresses at the very end of the address space.
#[test]
fn a_base_at_the_end() {
    let mut data = windows("System32/version.dll");
    let nt = module::nt_headers(&data).unwrap();
    data[nt + 48..nt + 56].copy_from_slice(&0xFFFF_FFFF_FFFF_0000u64.to_le_bytes());
    let f = File::new(data);
    for pos in (0..f.snap.len()).step_by(61) {
        links::at(&f.input(), pos);
        links::table(&f.input(), pos);
    }
    links::within(&f.input(), 0..f.snap.len());
}

/// A module that the user puts at the last address, too.
#[test]
fn a_module_of_the_user_at_the_end() {
    let project = know::Project { modules: [(u64::MAX, "last".to_string())].into(), ..Default::default() };
    let image = Arc::new(image::Image::live(Arch::X64, 0, None, vec![], vec![]));
    let known = know::assemble(100, Some(&image), Arch::X64, &know::Facts::default(), None, &project);
    assert_eq!(known.error, "");
}
