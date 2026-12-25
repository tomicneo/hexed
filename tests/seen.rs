//! What is remembered of a file from run to run: folding, recognising the code again, the limits and
//! the file on disk. The programs are made here, byte by byte, and never run.
mod dll;
use dll::*;
use hexed::{
    core::buffer::Buffer,
    dbg::{Batch, Entry, Module, Placed, Ran, Region, RegionKind, Spot, What, Writer, journal::Journal},
    re::{
        image,
        know::Knowledge,
        seen::{Build, CODE, Code, Data, Folder, Kinds, MARKS, Seen, Store, To},
    },
};
use std::{ops::Range, path::PathBuf, sync::Arc};

fn code<'a>(store: &'a Store, d: &Dll, rva: u32) -> &'a Code {
    &store.get(&d.build()).unwrap().code[&rva]
}

fn say(s: Option<&Seen>) -> String {
    format!("{:?}", s.map(|s| Seen { version: 0, ..s.clone() }))
}

/// A folder of its own for each test, gone afterwards.
struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("hexed-seen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Self(p)
    }
    fn store(&self) -> Store {
        let mut s = Store::default();
        s.folder = Some(self.0.clone());
        s
    }
    fn files(&self) -> Vec<PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(&self.0).into_iter().flatten().flatten().map(|f| f.path()).collect();
        v.sort();
        v
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Something of every kind.
fn everything(store: &mut Store, game: &Dll, other: &Dll) -> Vec<Build> {
    let call = |seq, offset, to| Entry::of(seq, at(0, offset), What::Call { to, name: Some("CreateFileW".into()), args: [0x1234_5678; 6], kinds: [Kinds::of(Kinds::TEXT | Kinds::HEAP); 6], texts: Box::new([(0, "C:/secret/plan.txt".into())]) });
    let back = |seq, call, value, error| Entry::of(seq, at(0, 0x1100), What::Return { call, value, kind: Kinds::of(Kinds::SMALL), error });
    let entries = vec![
        Entry { times: 9, at_least: true, ..branch(1, 0x1016, true) },
        branch(2, 0x1016, false),
        went(3, 0x1007, at(0, 0x1100), None),
        went(4, 0x1007, at(1, 0x1100), Some("helper!Open")),
        call(5, 0x1007, at(1, 0x1000)),
        back(6, 5, u64::MAX, 2),
        call(7, 0x1007, at(1, 0x1000)),
        // It went well, so what is there as the last error is from another call.
        back(8, 7, 0x44, 5),
        Entry::of(9, at(0, 0x1000), access(9, 0, game.base + 0x3010, Some(at(0, 0x3010)))),
        Entry::of(10, at(0, 0x1000), access(10, 0, HEAP + 8, None)),
        Entry::of(11, at(0, 0x1100), access(11, 0, 0x7777, None)),
        Entry::of(12, at(0, 0x1004), access(12, 0, 0x7777, None)),
    ];
    let marked = [(0x1000, true), (0x1018, false), (0x1100, true)].map(|(o, start)| Placed { at: at(0, o), round: 0, start });
    let ran = vec![Ran { at: at(0, 0x1000), round: 0, order: 7 }];
    fold_round(store, &[game, other], (0, "First"), Batch { entries, marked: marked.into(), ran, complete: Some(0), ..Default::default() })
}

#[test]
fn everything_comes_back_from_disk() {
    let (temp, game, other) = (Temp::new("round-trip"), Dll::new("game.exe", 1, 0x2_0000_0000), Dll::new("helper.dll", 2, 0x3_0000_0000));
    let mut store = temp.store();
    let changed = everything(&mut store, &game, &other);
    assert!(changed.contains(&game.build()) && changed.contains(&other.build()), "the function that was called learns its arguments");

    let c = code(&store, &game, 0x1016);
    assert_eq!((c.hits, c.at_least, c.taken, c.not_taken), (10, true, 9, 1));
    let c = code(&store, &game, 0x1007);
    assert_eq!(c.to.iter().map(|t| (t.build, t.rva, t.name.as_deref(), t.hits)).collect::<Vec<_>>(), [(0, 0x1100, None, 1), (1, 0x1100, Some("helper!Open"), 1), (1, 0x1000, Some("CreateFileW"), 2)]);
    assert_eq!((c.args[0].agreed(), c.value.agreed(), &c.errors[..]), (Some(Kinds(Kinds::TEXT | Kinds::HEAP)), Some(Kinds(Kinds::SMALL)), &[2][..]));
    let uses = [0x1000, 0x1100, 0x1004].map(|rva| code(&store, &game, rva).uses.iter().map(|u| u.data.clone()).collect::<Vec<_>>());
    assert_eq!(uses, [vec![Data::Module { build: 0, rva: 0x3010 }, Data::Block(0x40, 8)], vec![Data::Field("Player".into(), 0x18)], vec![Data::Elsewhere]]);
    let s = store.get(&game.build()).unwrap();
    assert_eq!((s.rounds[0].name.as_str(), s.rounds[0].complete, s.rounds[0].changed), ("First", true, false));
    assert_eq!(s.marks.iter().map(|(rva, m)| (*rva, m.start, m.marked, m.ran, m.order)).collect::<Vec<_>>(), [(0x1000, true, 1, 1, 7), (0x1018, false, 1, 0, 0), (0x1100, true, 1, 0, 0)]);

    store.save();
    assert_eq!(temp.files().len(), 2, "one for each file, and nothing half written");
    let mut again = temp.store();
    again.load(&game.build());
    assert_eq!(say(again.get(&game.build())), say(store.get(&game.build())));
    // Places, kinds and counts, but no value, text or path of the run.
    for f in temp.files() {
        let d = std::fs::read(f).unwrap();
        for not in [&b"secret"[..], b"work", b"plan", &0x1234_5678u32.to_le_bytes(), &(HEAP as u32).to_le_bytes(), &0x7777u32.to_le_bytes()] {
            assert!(!d.windows(not.len()).any(|w| w == not), "{not:?}");
        }
    }
    // A second session goes on where the first one stopped, in a round of its own.
    fold_round(&mut again, &[&game, &other], (0, "Second"), Batch { entries: vec![branch(1, 0x1016, true)], ran: vec![Ran { at: at(0, 0x1100), round: 0, order: 1 }], ..Default::default() });
    let s = again.get(&game.build()).unwrap();
    assert_eq!((s.code[&0x1016].taken, s.marks[&0x1100].ran, s.rounds.len()), (10, 2, 2));

    again.forget(&game.build());
    again.save();
    assert!(again.get(&game.build()).is_none() && temp.files().len() == 1);
    let mut later = temp.store();
    later.load(&game.build());
    assert!(later.get(&game.build()).is_none(), "forgotten is forgotten");
}

#[test]
fn damaged_and_foreign_files_are_ignored() {
    let (temp, game, other) = (Temp::new("damaged"), Dll::new("game.exe", 1, 0x2_0000_0000), Dll::new("helper.dll", 2, 0x3_0000_0000));
    let mut store = temp.store();
    everything(&mut store, &game, &other);
    store.save();
    let b = game.build();
    let path = temp.0.join(format!("{:08X}{:08X}{:08X}.bin", b.stamp, b.size, b.sum));
    let whole = std::fs::read(&path).unwrap();
    let load = |d: &[u8]| {
        std::fs::write(&path, d).unwrap();
        let mut s = temp.store();
        s.load(&b);
        s.get(&b).is_some()
    };
    assert!(load(&whole));
    for n in (0..whole.len()).step_by(7) {
        assert!(!load(&whole[..n]), "cut after {n} bytes");
    }
    for n in (0..whole.len()).step_by(11) {
        let mut d = whole.clone();
        d[n] ^= 0x40;
        assert!(!load(&d), "byte {n} is another one");
    }
    // Written properly, but by a version nobody here knows.
    let mut d = whole[..whole.len() - 4].to_vec();
    d[8..12].copy_from_slice(&99u32.to_le_bytes());
    let sum = crc32fast::hash(&d);
    d.extend(sum.to_le_bytes());
    assert!(!load(&d));
    // The name is that of another build with the same numbers.
    let mut twin = b.clone();
    twin.debug = Some(([1; 16], 1));
    std::fs::write(&path, &whole).unwrap();
    let mut s = temp.store();
    s.load(&twin);
    assert!(s.get(&twin).is_none());
}

#[test]
fn nothing_grows_without_end() {
    let game = Dll { file: { let mut f = Dll::new("game.exe", 1, 0).file; f.resize(SIZE as usize, 0); f }, ..Dll::new("game.exe", 1, 0x2_0000_0000) };
    let mut store = Store::default();
    // More places than there can be instructions: every byte of the code, in each of many rounds.
    let to = |k: u32| at(0, 0x1100 + k);
    let entries = (0..12).map(|k| went(k as u64, 0x1007, to(k), None)).chain((0..12).map(|k| Entry::of(20 + k, at(0, 0x1000), access(0, 0, game.base + 0x3000 + k, Some(at(0, 0x3000 + k as u32))))));
    let calls = (0..6).flat_map(|k| {
        let call = What::Call { to: at(0, 0x1100), name: Some("CreateFileW".into()), args: [0; 6], kinds: Default::default(), texts: Box::new([]) };
        [Entry::of(40 + k * 2, at(0, 0x1007), call), Entry::of(41 + k * 2, at(0, 0x1100), What::Return { call: 40 + k * 2, value: u64::MAX, kind: Kinds::UNKNOWN, error: 10 + k as u32 })]
    });
    fold(&mut store, &[&game], entries.chain(calls).collect());
    let c = code(&store, &game, 0x1007);
    assert_eq!((c.to.len(), c.more, &c.errors[..]), (8, true, &[10, 11, 12, 13][..]));
    assert_eq!(c.to[0].hits, 7, "what is there already still counts");
    let c = code(&store, &game, 0x1000);
    assert_eq!((c.uses.len(), c.more_uses), (8, true));

    // 40 rounds in which one place ran every other time, and another only in the first.
    for round in 0..40 {
        let placed = [0x1000, 0x1100].map(|o| Placed { at: at(0, o), round, start: true });
        let ran = [(round % 2 == 0).then_some(0x1000), (round == 0).then_some(0x1100)].into_iter().flatten().map(|o| Ran { at: at(0, o), round, order: 0 }).collect();
        fold_round(&mut store, &[&game], (round, "Again"), Batch { marked: placed.into(), ran, complete: Some(round), ..Default::default() });
    }
    let s = store.get(&game.build()).unwrap();
    assert_eq!((s.rounds.len(), s.marks[&0x1000].marked, s.marks[&0x1100].ran), (32, u32::MAX, 1), "the oldest rounds have become one");
    // Rounds 8 to 39 minus the one that was joined: the odd ones did not run.
    assert_eq!(s.marks[&0x1000].ran, (9..40).enumerate().filter(|(_, r)| r % 2 == 0).fold(1, |b, (i, _)| b | 1 << (i + 1)));
    assert!(s.rounds.iter().all(|r| r.complete));
}

/// A file with more code than may be remembered.
#[test]
fn a_large_module_is_kept_within_its_limits() {
    let size = (MARKS + 5000).next_multiple_of(0x1000) as u32 + 0x6000;
    let small = Dll::new("game.exe", 1, LIKES);
    let mut file = small.file.clone();
    file.resize(size as usize, 0x90);
    file[0x98 + 56..0x98 + 60].copy_from_slice(&size.to_le_bytes());
    let modules = [Module { size: size as u64, build: image::build(&|at, out| read(&file, at, out)), ..small.module() }];
    let folder = Folder { modules: &modules, regions: &[], round: (0, ""), recorded: false, bytes: &|va, out| read(&file, va - LIKES, out), failed: &|_, _| false, field: &|_| None, block: &|_| None };
    let temp = Temp::new("limits");
    let mut store = temp.store();
    let place = |i: usize| at(0, 0x6000 + i as u32);
    let marked = (0..MARKS + 10).map(|i| Placed { at: place(i), round: 0, start: false }).collect();
    let entries = (0..CODE + 10).map(|i| Entry::of(i as u64, place(i), What::Branch { taken: true })).collect();
    store.fold(&Batch { marked, entries, complete: Some(0), ..Default::default() }, &folder);
    let b = modules[0].build.clone().unwrap();
    let s = store.get(&b).unwrap();
    assert_eq!((s.marks.len(), s.code.len(), s.rounds[0].complete), (MARKS, CODE, false), "a round with places left out says nothing about the rest");
    // Room for all of it on disk too, and quick enough not to be felt.
    let began = std::time::Instant::now();
    store.save();
    let took = began.elapsed();
    let mut again = temp.store();
    again.load(&b);
    assert_eq!(again.get(&b).map(|s| (s.marks.len(), s.code.len())), Some((MARKS, CODE)));
    println!("saved in {took:?}, loaded in {:?}, {} KB", began.elapsed() - took, std::fs::metadata(&temp.files()[0]).unwrap().len() >> 10);
}

#[test]
fn an_address_in_another_build_is_never_made_up() {
    let game = Dll::new("game.exe", 1, 0x2_0000_0000);
    let (old, new) = (Dll::new("helper.dll", 2, 0x3_0000_0000), Dll::new("helper.dll", 3, 0x3_0000_0000));
    let mut store = Store::default();
    fold(&mut store, &[&game, &old], vec![went(1, 0x1007, at(1, 0x1100), Some("helper!Open")), went(2, 0x1007, at(1, 0x1000), None), went(3, 0x1007, at(0, 0x1100), None), Entry::of(4, at(0, 0x1000), access(0, 0, 0, Some(at(1, 0x3000))))]);

    let resolved = |shown: &Shown| {
        let ev = shown.ask(&store);
        let base = shown.modules.first().map_or(shown.image.base, |m| m.base);
        let (seen, c) = ev.code(base + 0x1007).unwrap();
        let to = |t: &To| (ev.address(seen, t.build, t.rva), t.name.clone());
        let Data::Module { build, rva } = ev.code(base + 0x1000).unwrap().1.uses[0].data else { panic!() };
        (c.to.iter().map(to).collect::<Vec<_>>(), ev.address(seen, build, rva))
    };
    let open = Some("helper!Open".to_string());
    assert_eq!(resolved(&Shown::memory(&[&game, &old])), (vec![(Some(0x3_0000_1100), open.clone()), (Some(0x3_0000_1000), None), (Some(0x2_0000_1100), None)], Some(0x3_0000_3000)));
    // The other build sits at the very same address under the very same name.
    assert_eq!(resolved(&Shown::memory(&[&game, &new])), (vec![(None, open.clone()), (None, None), (Some(0x2_0000_1100), None)], None));
    // Without a program only the file itself is there.
    assert_eq!(resolved(&Shown::file(&game)), (vec![(None, open), (None, None), (Some(LIKES + 0x1100), None)], None));

    // And both have a memory of their own.
    fold(&mut store, &[&old], vec![branch(5, 0x1016, true)]);
    assert!(Shown::file(&old).ask(&store).code(LIKES + 0x1016).is_some());
    assert!(Shown::file(&new).ask(&store).code(LIKES + 0x1016).is_none());
    fold(&mut store, &[&new], vec![branch(6, 0x1016, false)]);
    let taken = |d: &Dll| { let c = code(&store, d, 0x1016); (c.taken, c.not_taken) };
    assert_eq!((taken(&old), taken(&new)), ((1, 0), (0, 1)));
}

#[test]
fn a_fact_sleeps_while_its_instruction_is_another() {
    let game = Dll::new("game.exe", 1, 0x2_0000_0000);
    let mut store = Store::default();
    let places = [0x1000, 0x1004, 0x1007, 0x100C, 0x1016, 0x1018];
    fold(&mut store, &[&game], places.iter().map(|o| went(*o as u64, *o, at(0, 0x1100), None)).collect());
    // Which facts are awake, and for which of those the function is untouched.
    let awake = |shown: &Shown, base: u64| {
        let ev = shown.ask(&store);
        let facts = places.map(|o| ev.code(base + o as u64).map(|(_, c)| ev.undisturbed(base + o as u64, &c.print)));
        (places.iter().zip(facts).filter(|(_, f)| f.is_none()).map(|(o, _)| *o).collect::<Vec<_>>(), facts.iter().all(|f| *f == Some(true)))
    };
    assert_eq!(awake(&Shown::file(&game), LIKES), (vec![], true));
    // The loader puts another address into the instruction at 100C, which changes nothing.
    for base in [0x2_0000_0000, 0x7FF6_1234_0000, LIKES] {
        let moved = Dll { base, ..game.clone() };
        assert_eq!(moved.memory()[0x100E..0x1016] == game.file[0x100E..0x1016], base == LIKES);
        assert_eq!(awake(&Shown::memory(&[&moved]), base), (vec![], true), "{base:X}");
    }
    // The displacement of a field, the constant of a comparison, the distance of a call, and the
    // address itself: each belongs to its instruction.
    let changes: [(Range<u32>, u32); 4] = [(0x1003..0x1004, 0x1000), (0x1006..0x1007, 0x1004), (0x1008..0x1009, 0x1007), (0x100E..0x100F, 0x100C)];
    for (bytes, sleeps) in changes {
        let other = game.clone().patched(bytes.start, &[0x33]);
        assert_eq!(awake(&Shown::file(&other), LIKES).0, [sleeps]);
        assert_eq!(awake(&Shown::memory(&[&other]), game.base).0, [sleeps]);
        // The rest is still said, as seen before the code around it was changed.
        let shown = Shown::file(&other);
        let ev = shown.ask(&store);
        assert!(places.iter().filter(|o| **o != sleeps).all(|o| !ev.undisturbed(LIKES + *o as u64, &ev.code(LIKES + *o as u64).unwrap().1.print)));
    }
    // Put back, it is awake again. A change in another function was never noticed.
    assert_eq!(awake(&Shown::file(&game.clone().patched(0x1110, &[0xCC])), LIKES), (vec![], true));

    // What the user changes only puts it to sleep, also while the program goes on there.
    let other = game.clone().patched(0x1006, &[0x33]);
    fold(&mut store, &[&other], vec![Entry { changed: true, ..went(30, 0x1004, at(0, 0x1100), None) }]);
    assert_eq!(code(&store, &game, 0x1004).hits, 1);
    // A program that does it itself, such as one that unpacks its code, has made another instruction.
    fold(&mut store, &[&other], vec![went(31, 0x1004, at(0, 0x1101), None), went(32, 0x1004, at(0, 0x1101), None)]);
    let c = code(&store, &game, 0x1004);
    assert_eq!((c.hits, c.to.len(), c.to[0].rva), (2, 1, 0x1101));
}

/// The rule of `dbg::keep`, on the way into what is kept.
#[test]
fn what_the_user_made_happen_is_not_kept() {
    let game = Dll::new("game.exe", 1, 0x2_0000_0000);
    let mut store = Store::default();
    let call = What::Call { to: at(0, 0x1100), name: Some("CreateFileW".into()), args: [0; 6], kinds: [Kinds::of(Kinds::TEXT); 6], texts: Box::new([]) };
    let back = |value| What::Return { call: 3, value, kind: Kinds::of(Kinds::ZERO), error: 2 };
    let forced = |e: Entry| Entry { forced: true, ..e };
    fold(&mut store, &[&game], vec![forced(branch(1, 0x1016, true)), forced(went(2, 0x1018, at(0, 0x1100), None))]);
    assert!(store.get(&game.build()).is_none_or(|s| s.code.is_empty()));

    // Before anything was changed.
    let round = |store: &mut Store, entries, ran| {
        let ran = if ran { vec![Ran { at: at(0, 0x1100), round: 0, order: 1 }] } else { vec![] };
        fold_round(store, &[&game], (0, ""), Batch { entries, marked: vec![Placed { at: at(0, 0x1100), round: 0, start: true }], ran, ..Default::default() })
    };
    round(&mut store, vec![branch(1, 0x1016, true)], false);
    assert!(!store.get(&game.build()).unwrap().rounds[0].changed);
    // After it: where things went and what they were, but no branch and no error.
    let entries = [branch(2, 0x1016, false), Entry::of(3, at(0, 0x1007), call), Entry::of(4, at(0, 0x1100), back(u64::MAX))].map(|e| Entry { changed: true, ..e });
    round(&mut store, entries.into(), true);
    let c = code(&store, &game, 0x1016);
    assert_eq!((c.hits, c.taken, c.not_taken), (1, 1, 0));
    let c = code(&store, &game, 0x1007);
    assert_eq!((c.to.len(), c.args[0], c.value, c.errors.len()), (1, Kinds::of(Kinds::TEXT), Kinds::of(Kinds::ZERO), 0));
    let s = store.get(&game.build()).unwrap();
    assert!(s.rounds[0].changed && s.marks[&0x1100].ran == 1, "it ran, and the round says after what");
    // A new start is a new program.
    store.started();
    round(&mut store, vec![branch(1, 0x1016, true)], false);
    assert_eq!(store.get(&game.build()).unwrap().rounds.iter().map(|r| r.changed).collect::<Vec<_>>(), [true, false]);

    // Which instruction wrote there is not certain, so none is said to have.
    let mut store = Store::default();
    let unsure = |writer| { let What::Access { write, size, address, to, base, frame, old, new, .. } = access(0, 0, HEAP, None) else { panic!() }; What::Access { write, size, address, to, base, frame, old, new, writer } };
    fold(&mut store, &[&game], vec![Entry::of(1, at(0, 0x1000), unsure(Writer::JustBefore)), Entry::of(2, at(0, 0x1000), unsure(Writer::Outside))]);
    assert!(store.get(&game.build()).is_none_or(|s| s.code.is_empty()));
}

/// Numbers in a recording begin at 0 as well, so a return in it must not end a call of the run.
#[test]
fn a_recording_does_not_mix_with_the_run() {
    let game = Dll::new("game.exe", 1, 0x2_0000_0000);
    let modules = [game.module()];
    let memory = game.memory();
    let mut store = Store::default();
    let mut fold = |recorded, entries| {
        let folder = Folder { modules: &modules, regions: &[], round: (0, ""), recorded, bytes: &|va, out| read(&memory, va - game.base, out), failed: &|_, _| true, field: &|_| None, block: &|_| None };
        store.fold(&Batch { entries, ..Default::default() }, &folder);
    };
    let call = |seq, offset| Entry::of(seq, at(0, offset), What::Call { to: at(0, 0x1100), name: Some("f".into()), args: [0; 6], kinds: Default::default(), texts: Box::new([]) });
    let back = |seq, call, error| Entry::of(seq, at(0, 0x1100), What::Return { call, value: 0, kind: Kinds::of(Kinds::ZERO), error });
    fold(false, vec![call(1, 0x1007)]);
    fold(true, vec![call(1, 0x1018), back(2, 1, 50)]);
    fold(false, vec![back(2, 1, 60)]);
    assert_eq!([0x1007, 0x1018].map(|o| code(&store, &game, o).errors.clone()), [vec![60], vec![50]]);
}

#[test]
fn nothing_about_windows_itself_is_written() {
    let temp = Temp::new("windows");
    let root = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let path: &'static str = Box::leak(format!("{}/System32/", root.to_uppercase()).into_boxed_str());
    let library = Dll { path, ..Dll::new("kernel32.dll", 1, 0x2_0000_0000) };
    let beside = Dll { path: "C:/WindowsApps/", ..Dll::new("game.exe", 2, 0x3_0000_0000) };
    let mut store = temp.store();
    fold(&mut store, &[&library, &beside], vec![branch(1, 0x1016, true), Entry { at: at(1, 0x1016), ..branch(2, 0, true) }]);
    store.save();
    assert!(store.get(&library.build()).is_some(), "it is known for as long as hexed runs");
    assert_eq!(temp.files().len(), 1);
}

/// Memory and file say the same about a real program: this one.
#[test]
fn a_real_file_agrees_with_itself_in_memory() {
    let file = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let image = image::parse(&file).unwrap();
    // The loader has put this very program where it now runs.
    let base = image.base;
    let mut memory = vec![0; image.span().unwrap().end.wrapping_sub(base) as usize];
    for s in image.sections.iter().filter(|s| s.va >= base) {
        let n = s.size.min(s.vsize) as usize;
        memory[(s.va - base) as usize..][..n].copy_from_slice(&file[s.offset as usize..][..n]);
    }
    let slide = 0x7000_0000u64;
    for (rva, size) in image::relocations(&|at, out| read(&memory, at, out)) {
        let r = rva as usize..rva as usize + size as usize;
        let mut v = [0; 8];
        v[..size as usize].copy_from_slice(&memory[r.clone()]);
        memory[r].copy_from_slice(&u64::from_le_bytes(v).wrapping_add(slide).to_le_bytes()[..size as usize]);
    }
    let modules = [Module { name: "test.exe".into(), path: "C:/work/test.exe".into(), base: base + slide, size: memory.len() as u64, build: image.build.clone() }];
    let folder = Folder { modules: &modules, regions: &[Region { range: 0..1, kind: RegionKind::Private, read: true, write: true, exec: false, guard: false }], round: (0, ""), recorded: false, bytes: &|va, out| read(&memory, va - base - slide, out), failed: &|_, _| false, field: &|_| None, block: &|_| None };
    let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
    let insns = hexed::re::disasm::disassemble(&Buffer::from_vec(file.clone()).snapshot(), Some(&Arc::new(image.clone())), hexed::re::disasm::Mode { arch: image.arch, thumb: false }, text.offset, 3000);
    let entries = insns.iter().map(|i| Entry::of(i.offset, Spot { module: 0, offset: i.va - base }, What::Branch { taken: true })).collect();
    let mut store = Store::default();
    store.fold(&Batch { entries, ..Default::default() }, &folder);
    let shown = Shown { image: Arc::new(image), snap: Buffer::from_vec(file).snapshot(), know: Knowledge::default(), journal: Journal::default(), modules: vec![] };
    let ev = shown.ask(&store);
    let lost: Vec<_> = insns.iter().filter(|i| !ev.code(i.va).is_some_and(|(_, c)| ev.undisturbed(i.va, &c.print))).map(|i| format!("{:X} {}", i.va, i.text())).collect();
    assert!(insns.len() > 1000 && lost.is_empty(), "{lost:?}");
}
