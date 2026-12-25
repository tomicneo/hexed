//! What was seen while a program ran becomes names, types, references and lists of functions, and
//! gives way to whoever knows better.
mod dll;
use dll::*;
use hexed::{
    core::jobs::Token,
    dbg::{Batch, Entry, Module, Place, Placed, Ran, Region, RegionKind, What, live},
    re::{
        call::{self, Form, Sig},
        image::{Arch, Symbol, SymbolKind},
        know::{self, Facts, Knowledge, Project},
        seen::{Digest, Kinds, Slot, Store},
        sym::{self, Loaded, Options, Source},
        types::Origin,
        version::Differences,
        xref::{self, Aim, Xref},
    },
    ui::learn,
};
use std::{sync::Arc, time::{Duration, Instant}};

/// Where the function that is called begins.
const CALLEE: u32 = 0x1100;

fn game() -> Dll {
    Dll::new("game.exe", 1, 0x2_0000_0000)
}

fn called(seq: u64, first: Kinds) -> Entry {
    let kinds = [first, Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN];
    Entry::of(seq, at(0, 0x1007), What::Call { to: at(0, CALLEE), name: None, args: [0; 6], kinds, texts: Box::new([]) })
}

fn digest(store: &Store, shown: &Shown, d: &Dll) -> Digest {
    let base = shown.image.base;
    store.digest(&[(d.build(), base)]).map(|make| make(&|va, out| read(&d.file, va - base, out))).unwrap_or_default()
}

/// What a document about the file knows.
fn learned(store: &Store, d: &Dll, facts: &Facts, project: &Project) -> Knowledge {
    let shown = Shown::file(d);
    let seen = digest(store, &shown, d);
    know::assemble(shown.snap.len(), Some(&shown.image), Arch::X64, facts, Some(&seen), project)
}

fn sig(k: &Knowledge) -> Option<&Sig> {
    k.sigs.get(&(LIKES + CALLEE as u64)).map(|s| &**s)
}

fn symbol(name: &str, rva: u32, source: Source, detail: &str) -> Symbol {
    Symbol { name: name.into(), va: LIKES + rva as u64, source, detail: detail.into(), ..Default::default() }
}

fn debug(symbols: Vec<Symbol>) -> Facts {
    Facts { debug: Loaded { symbols, ..Default::default() }, ..Default::default() }
}

#[test]
fn agreement_makes_a_type_and_one_disagreement_takes_it_back() {
    let (game, mut store) = (game(), Store::default());
    let text = Kinds::of(Kinds::TEXT | Kinds::HEAP);
    let mut call = |kinds| {
        store_call(&mut store, &game, kinds);
        let k = learned(&store, &game, &Facts::default(), &Project::default());
        let remark = Shown::file(&game).ask(&store).code(LIKES + 0x1007).unwrap().1.args[0];
        (sig(&k).map(|s| (s.params[0].form.clone(), s.params.len(), s.origin)), remark)
    };
    let (none, remark) = call(text);
    assert!(none.is_none() && remark.has(Kinds::TEXT), "seen once is a remark, not a type");
    let (typed, _) = call(Kinds::of(Kinds::TEXT | Kinds::STACK));
    assert_eq!(typed, Some((Form::Text, 1, Origin::Seen)));
    // Nobody could look at it that time, which says nothing.
    let (same, remark) = call(Kinds::UNKNOWN);
    assert_eq!((same, remark.has(Kinds::TEXT)), (typed, true));
    let (gone, remark) = call(Kinds::of(Kinds::SMALL));
    assert!(gone.is_none() && remark != Kinds::UNKNOWN && !remark.has(Kinds::TEXT));
    assert!(call(text).0.is_none(), "and it stays taken back");
}

fn store_call(store: &mut Store, d: &Dll, kinds: Kinds) {
    fold(store, &[d], vec![called(1, kinds)]);
}

#[test]
fn whoever_knows_better_keeps_the_word() {
    let (game, mut store) = (game(), Store::default());
    for _ in 0..2 {
        store_call(&mut store, &game, Kinds::of(Kinds::TEXT));
    }
    let nobody = learned(&store, &game, &Facts::default(), &Project::default());
    assert_eq!(sig(&nobody).map(|s| s.origin), Some(Origin::Seen));
    // Debug information says what it takes, so what was seen adds no signature of its own.
    let member = Symbol { raw: Some("?open@Widget@@QEAA_NH@Z".into()), ..symbol("Widget::open", CALLEE, Source::Debug, "bool (int)") };
    let file = debug(vec![member]);
    let known = learned(&store, &game, &file, &Project::default());
    assert!(sig(&known).is_none());
    // Signatures in C are read by `call::parse`, which may not be there yet.
    let reads = call::parse("int f(int a)", &known.types, 64).is_ok();
    let s = know::symbol_at(known.image.as_ref().unwrap(), LIKES + CALLEE as u64).unwrap();
    let s = know::described(s, &known.types, 64);
    assert_eq!(s.map(|s| (s.origin, s.params.len(), s.name)), reads.then(|| (Origin::Known, 2, "Widget::open".into())), "with the object it belongs to");
    // Without parameters a name says nothing about them.
    let bare = debug(vec![symbol("open", CALLEE, Source::Debug, "")]);
    assert_eq!(sig(&learned(&store, &game, &bare, &Project::default())).map(|s| (s.origin, s.name.clone())), Some((Origin::Seen, "open".into())));
    // The user comes before everybody.
    let mut project = Project::default();
    project.protos.insert(LIKES + CALLEE as u64, "int check(int a, int b)".into());
    for facts in [&Facts::default(), &file] {
        let k = learned(&store, &game, facts, &project);
        assert!(!reads || sig(&k).is_some_and(|s| s.origin == Origin::User && s.params.len() == 2), "{:?}", sig(&k));
    }
}

/// `call [slot]` at 1200, `call rax` at 1206, `mov [3010], eax` at 1208, `ret`.
fn busy() -> Dll {
    let mut code = vec![0xFF, 0x15];
    code.extend((SLOT - 0x1206).to_le_bytes());
    code.extend([0xFF, 0xD0, 0x89, 0x05]);
    code.extend((0x3010u32 - 0x120E).to_le_bytes());
    code.push(0xC3);
    game().patched(0x1200, &code)
}
const SLOT: u32 = 0x3020;

#[test]
fn a_pointer_is_named_after_where_it_led() {
    let (game, windows, mut store) = (busy(), Dll::new("kernel32.dll", 7, 0x7FF0_0000_0000), Store::default());
    let name = |store: &Store, facts: &Facts, project: &Project| {
        let k = learned(store, &game, facts, project);
        know::symbol_at(k.image.as_ref().unwrap(), LIKES + SLOT as u64).map(|s| (s.name.clone(), s.source))
    };
    let open = |seq| went(seq, 0x1200, at(1, 0x1000), Some("kernel32!CreateFileW"));
    fold(&mut store, &[&game, &windows], vec![open(1)]);
    assert_eq!(name(&store, &Facts::default(), &Project::default()), None, "once is a sighting");
    fold(&mut store, &[&game, &windows], vec![open(2)]);
    let (n, source) = name(&store, &Facts::default(), &Project::default()).unwrap();
    assert!(n.contains("CreateFileW") && source == Source::Seen, "{n}");
    // Something worked out gives way, a name from debug information or the user does not.
    let found = |source| debug(vec![symbol("g_open", SLOT, source, "")]);
    assert_eq!(name(&store, &found(Source::Derived), &Project::default()).unwrap().1, Source::Seen);
    assert_eq!(name(&store, &found(Source::Debug), &Project::default()).unwrap(), ("g_open".into(), Source::Debug));
    let mut project = Project::default();
    project.names.insert(LIKES + SLOT as u64, "mine".into());
    assert_eq!(name(&store, &found(Source::Debug), &project).unwrap(), ("mine".into(), Source::User));
    // Bytes that make the call go through another pointer say nothing about that one.
    let other = game.clone().patched(0x1202, &(0x3040u32 - 0x1206).to_le_bytes());
    let k = learned(&store, &other, &Facts::default(), &Project::default());
    let named = |rva: u32| know::symbol_at(k.image.as_ref().unwrap(), LIKES + rva as u64).is_some();
    assert_eq!((named(SLOT), named(0x3040)), (false, false));
    // It leads somewhere else, so it has no single name any more.
    fold(&mut store, &[&game, &windows], vec![went(3, 0x1200, at(1, 0x1100), Some("kernel32!CloseHandle"))]);
    assert_eq!(name(&store, &Facts::default(), &Project::default()), None);
}

#[test]
fn a_pointer_says_which_library_it_led_to() {
    // A second `call [slot]`, at 1220.
    let game = busy().patched(0x1220, &[0xFF, 0x15]).patched(0x1222, &(SLOT - 0x1226).to_le_bytes());
    let (windows, evil) = (Dll::new("kernel32.dll", 7, 0x7FF0_0000_0000), Dll::new("evil\u{202E}.dll", 8, 0x7FF1_0000_0000));
    let calls = |entries: Vec<Entry>| {
        let mut store = Store::default();
        fold(&mut store, &[&game, &windows, &evil], entries);
        let k = learned(&store, &game, &Facts::default(), &Project::default());
        know::symbol_at(k.image.as_ref().unwrap(), LIKES + SLOT as u64).map(|s| (s.name.clone(), s.detail.clone()))
    };
    let to_windows = |seq| went(seq, 0x1200, at(1, 0x1000), Some("CreateFileW"));
    let to_evil = |seq, name: &str| went(seq, 0x1220, at(2, 0x1100), Some(name));
    assert_eq!(calls(vec![to_windows(1), to_windows(2)]).unwrap(), ("CreateFileW".into(), "calls through it went to kernel32.dll".into()));
    // Another function of the same name took its place, which is what whoever hooks it does.
    assert_eq!(calls(vec![to_windows(1), to_windows(2), to_evil(3, "CreateFileW"), to_evil(4, "CreateFileW")]), None);
    // Names come from the program, and reach no further than themselves.
    let (name, detail) = calls(vec![to_evil(1, "Create\nFile\u{202E}W"), to_evil(2, "Create\nFile\u{202E}W")]).unwrap();
    assert_eq!((&*name, &*detail), ("CreateFileW", "calls through it went to evil.dll"));
    let long = "A".repeat(5000);
    assert_eq!(calls(vec![to_evil(1, &long), to_evil(2, &long)]).unwrap().0.len(), 1000);
}

#[test]
fn a_name_of_the_user_changes_nothing_but_the_name() {
    let (game, mut store) = (game(), Store::default());
    for _ in 0..2 {
        store_call(&mut store, &game, Kinds::of(Kinds::SMALL));
    }
    let mut project = Project::default();
    project.names.insert(LIKES + CALLEE as u64, "my_open".into());
    project.names.insert(LIKES + SLOT as u64, "my_reader".into());
    // Whether the debug information comes with the file, or with the memory of the program.
    let member = Symbol { raw: Some("?open@Widget@@QEAA_NH@Z".into()), ..symbol("Widget::open", CALLEE, Source::Debug, "bool (int)") };
    let import = Symbol { kind: SymbolKind::Import, ..symbol("ReadFile", SLOT, Source::File, "KERNEL32.dll") };
    let shown = Shown::file(&game);
    let seen = digest(&store, &shown, &game);
    let with = |image: Vec<Symbol>, facts: Facts| know::assemble(SIZE as u64, Some(&Arc::new(shown.image.with_symbols(image))), Arch::X64, &facts, Some(&seen), &project);
    for k in [with(vec![import.clone()], debug(vec![member.clone()])), with(vec![import.clone(), member.clone()], Facts::default())] {
        let reads = call::parse("int f(int a)", &k.types, 64).is_ok();
        let s = sig(&k).map(|s| (s.name.as_str(), s.origin, s.params.len()));
        assert_eq!(s, reads.then_some(("my_open", Origin::Known, 2)), "what was seen does not replace what the PDB says");
        // The library knows it by its own name still.
        let s = know::symbol_at(k.image.as_ref().unwrap(), LIKES + SLOT as u64).unwrap();
        assert_eq!((s.name.as_str(), s.raw.as_deref(), s.kind), ("my_reader", Some("ReadFile"), SymbolKind::Import));
    }
    // What nobody describes is still known by what was seen, under the new name.
    let k = with(vec![], Facts::default());
    assert_eq!(sig(&k).map(|s| (s.name.as_str(), s.origin)), Some(("my_open", Origin::Seen)));
}

/// What the user says about types leaves the image as it is, and everything else comes out the same.
#[test]
fn types_alone_are_put_together_like_everything() {
    let (game, mut store) = (busy(), Store::default());
    for _ in 0..2 {
        store_call(&mut store, &game, Kinds::of(Kinds::TEXT));
    }
    let shown = Shown::file(&game);
    let seen = digest(&store, &shown, &game);
    let member = Symbol { raw: Some("?open@Widget@@QEAA_NH@Z".into()), ..symbol("Widget::open", CALLEE, Source::Debug, "bool (int)") };
    let facts = Facts { starts: [LIKES + 0x1000].into(), warning: Some("It is another build".into()), ..debug(vec![member, symbol("other", 0x1200, Source::Debug, "")]) };
    let mut project = Project::default();
    project.names.insert(LIKES + CALLEE as u64, "my_open".into());
    project.names.insert(LIKES + 0x1200, String::new());
    project.modules.insert(LIKES + 0x5000, "late.dll".into());
    let whole = |p: &Project| know::assemble(shown.snap.len(), Some(&shown.image), Arch::X64, &facts, Some(&seen), p);
    let old = whole(&project);
    // The line in the middle cannot be read, and the types around it can be used all the same.
    project.source = "struct Player {\n    int health;\n};\nstruct Wrong { NO_SUCH_TYPE x; };\nstruct Party {\n    Player all[4];\n};\n".into();
    project.types.insert(0x3000, ("Party".into(), "g_party".into()));
    project.notes.insert(0x3000, "a note".into());
    project.protos.insert(LIKES + 0x1200, "int hurt(Player *p, int by)".into());
    project.holds.insert((LIKES + 0x1200, 1), vec![(0..8, "Player".into())]);
    project.slots.insert((LIKES + 0x1200, -8), ("n".into(), "int".into()));
    project.vars.insert(LIKES + 0x1200, vec![]);
    let (a, b) = (whole(&project), know::retype(&old, shown.snap.len(), Some(&shown.image), Arch::X64, &facts, Some(&seen), &project));
    assert!(Arc::ptr_eq(old.image.as_ref().unwrap(), b.image.as_ref().unwrap()));
    let libs = |k: &Knowledge| k.types.libs.iter().map(|l| (l.name.clone(), l.defs.clone())).collect::<Vec<_>>();
    assert!(libs(&a) == libs(&b));
    assert_eq!((a.marks.all(), &a.notes, &a.error, &a.warning), (b.marks.all(), &b.notes, &b.error, &b.warning));
    assert_eq!((&a.sigs, &a.holds, &a.slots, &a.vars, &a.starts), (&b.sigs, &b.holds, &b.slots, &b.vars, &b.starts));
    let symbols = |k: &Knowledge| format!("{:?}", k.image.as_ref().unwrap().symbols);
    assert_eq!(symbols(&a), symbols(&b));
    // And there was something to compare.
    assert!(b.error.starts_with("line 4: ") && b.types.get("Wrong").is_none_or(|d| d.size == 0), "{}", b.error);
    assert_eq!((b.types.get("Player").map(|d| d.size), b.types.get("Party").map(|d| d.size)), (Some(4), Some(16)));
    assert!(b.marks.all().iter().any(|m| m.range == (0x3000..0x3010)));
    assert_eq!(b.sigs.get(&(LIKES + CALLEE as u64)).map(|s| (s.name.as_str(), s.origin)), Some(("my_open", Origin::Known)));
    assert_eq!(b.sigs.len(), 2);
}

/// The memory of a program shows several files, far from each other.
#[test]
fn every_file_in_memory_is_known_by_what_was_seen_of_it() {
    let (main, own) = (busy(), Dll::new("own.dll", 2, 0x7FF0_0000_0000));
    let mut store = Store::default();
    let kinds = [Kinds::of(Kinds::TEXT), Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN, Kinds::UNKNOWN];
    let call = |seq, module| Entry::of(seq, at(module, 0x1007), What::Call { to: at(module, CALLEE), name: None, args: [0; 6], kinds, texts: Box::new([]) });
    // `call rax` goes to the other file each time.
    fold(&mut store, &[&main, &own], vec![call(1, 0), call(2, 0), call(3, 1), call(4, 1), went(5, 0x1206, at(1, CALLEE), None), went(6, 0x1206, at(1, CALLEE), None)]);
    let shown = Shown::memory(&[&main, &own]);
    let ask = |shown: &Shown| {
        let read = |va: u64, out: &mut [u8]| hexed::re::evidence::bytes(&shown.image, &shown.snap, va, out);
        store.digest(&[(main.build(), main.base), (own.build(), own.base)]).unwrap()(&read)
    };
    let d = ask(&shown);
    assert_eq!(d.targets.get(&(main.base + 0x1206)), Some(&(own.base + CALLEE as u64)));
    let k = know::assemble(shown.snap.len(), Some(&shown.image), Arch::X64, &Facts::default(), Some(&d), &Project::default());
    let known = |d: &Dll| k.sigs.get(&(d.base + CALLEE as u64)).map(|s| s.params[0].form.clone());
    assert_eq!((known(&main), known(&own)), (Some(Form::Text), Some(Form::Text)));
    // One of them has other code there by now.
    let d = ask(&Shown::memory(&[&main, &own.clone().patched(CALLEE, &[0xC3])]));
    assert_eq!(d.args.keys().collect::<Vec<_>>(), [&(main.base + CALLEE as u64)]);
}

fn round(store: &mut Store, d: &Dll, n: u32, marked: &[u32], ran: &[u32], complete: bool) {
    let marked = marked.iter().map(|o| Placed { at: at(0, *o), round: n, start: true }).collect();
    let ran = ran.iter().enumerate().map(|(i, o)| Ran { at: at(0, *o), round: n, order: i as u32 }).collect();
    fold_round(store, &[d], (n, "Round"), Batch { marked, ran, complete: complete.then_some(n), ..Default::default() });
}

#[test]
fn an_incomplete_round_says_of_nothing_that_it_did_not_run() {
    let (game, mut store) = (game(), Store::default());
    let shown = Shown::file(&game);
    let read = |rva: u64, out: &mut [u8]| read(&game.file, rva, out);
    let ask = |store: &Store, n| store.functions(&game.build(), n, true).unwrap()(LIKES, &read);
    let ran = |store: &Store, rva: u32| shown.ask(store).ran(LIKES + rva as u64);
    round(&mut store, &game, 0, &[0x1000, 0x1100, 0x1200], &[0x1000], false);
    let f = ask(&store, 0);
    assert_eq!((&f.ran[..], f.idle.len(), f.new.len()), (&[0x1000][..], 0, 0), "nothing is new in the first round");
    assert_eq!([0x1000, 0x1100, 0x1300].map(|o| ran(&store, o)), [Some(true), None, None]);
    // Every mark is in place now, so silence means something.
    round(&mut store, &game, 1, &[0x1000, 0x1100, 0x1200], &[0x1200], true);
    let f = ask(&store, 1);
    assert_eq!((&f.ran[..], &f.new[..], &f.idle[..]), (&[0x1000, 0x1200][..], &[0x1200][..], &[0x1100][..]));
    assert_eq!([0x1000, 0x1100, 0x1200, 0x1300].map(|o| ran(&store, o)), [Some(true), Some(false), Some(true), None]);
    assert_eq!(store.newest(&game.build()), Some(0x1200));
    // On the stack of a thread when the round begins: it runs, and is not new.
    store.under_way([(game.build(), 0x1100)]);
    round(&mut store, &game, 2, &[0x1000, 0x1100, 0x1200], &[], false);
    assert!(!store.ran_in(2), "so it can still be named");
    round(&mut store, &game, 2, &[0x1000, 0x1100, 0x1200], &[0x1100], true);
    let f = ask(&store, 2);
    assert_eq!((f.new.len(), f.idle.len(), f.ran.len()), (0, 0, 3));
    // Another start of the program begins from nothing, and remembers what ran.
    store.started();
    round(&mut store, &game, 0, &[0x1000], &[], true);
    assert_eq!((ask(&store, 0).new.len(), ask(&store, 0).ran.len()), (0, 3));
    // Rounds can be called something, and only this start's.
    assert!(!store.ran_in(0));
    store.name_round(0, "Clicked Check");
    let names: Vec<String> = store.get(&game.build()).unwrap().rounds.iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["Round", "Round", "Round", "Clicked Check"]);
}

#[test]
fn references_that_were_seen_join_those_that_were_found() {
    let (game, mut store) = (busy(), Store::default());
    let shown = Shown::file(&game);
    let row = |x: &Xref| ((x.va - LIKES) as u32, x.seen, x.write, x.ran);
    let to = |store: &Store, rva: u32, len: u32| {
        let found = xref::find(&shown.snap, &shown.image, LIKES + rva as u64, &Token::default());
        xref::merged(found, &shown.snap, &shown.image, store, &Aim { build: game.build(), rva: rva..rva + len })
    };
    assert_eq!(to(&store, CALLEE, 1).iter().map(row).collect::<Vec<_>>(), [(0x1007, 0, None, false)]);

    fold(&mut store, &[&game], vec![
        went(1, 0x1206, at(0, CALLEE), None),
        Entry { times: 11, ..went(2, 0x1206, at(0, CALLEE), None) },
        Entry::of(3, at(0, 0x1208), access(3, 0, game.base + 0x3010, Some(at(0, 0x3010)))),
    ]);
    let rows = to(&store, CALLEE, 1);
    assert_eq!(rows.iter().map(row).collect::<Vec<_>>(), [(0x1007, 0, None, false), (0x1206, 12, None, true)]);
    assert!(rows[1].text.contains("call") && rows[1].len == 2 && shown.image.offset_to_va(rows[1].offset) == Some(rows[1].va));
    // Read from the code and seen while it ran: one row, which now knows that it writes.
    let rows = to(&store, 0x3010, 4);
    assert_eq!(rows.iter().map(row).collect::<Vec<_>>(), [(0x1208, 1, Some(true), true)]);
    // Any byte of it will do, and none beside it.
    assert_eq!((to(&store, 0x3013, 1).len(), to(&store, 0x3014, 4).len()), (1, 0));
    let used: Vec<_> = store.used(&game.build()).map(|(r, n)| (r.start, r.end, n)).collect();
    assert_eq!(used, [(0x3010, 0x3014, 1)]);
    // The instruction has been replaced since: what was seen there sleeps.
    let other = Shown::file(&game.clone().patched(0x1206, &[0x90, 0x90]));
    let rows = xref::merged(vec![], &other.snap, &other.image, &store, &Aim { build: game.build(), rva: CALLEE..CALLEE + 1 });
    assert!(rows.is_empty(), "{rows:?}");
}

/// A call that never came back leaves what follows it unseen, however much of the block ran.
#[test]
fn what_follows_a_call_ran_only_if_it_was_seen() {
    // Seven bytes that go straight on or call, then `mov [3010], eax; ret`.
    let ran = |first: &[u8]| {
        let mut c = first.to_vec();
        c.extend([0x89, 0x05]);
        c.extend((0x3010 - (0x1100 + c.len() as u32 + 4)).to_le_bytes());
        c.push(0xC3);
        let (game, mut store) = (game().patched(0x1100, &c), Store::default());
        round(&mut store, &game, 0, &[0x1100], &[0x1100], true);
        let shown = Shown::file(&game);
        let found = xref::find(&shown.snap, &shown.image, LIKES + 0x3010, &Token::default());
        let rows = xref::merged(found, &shown.snap, &shown.image, &store, &Aim { build: game.build(), rva: 0x3010..0x3011 });
        rows.iter().map(|r| r.ran).collect::<Vec<_>>()
    };
    assert_eq!(ran(&[0x90, 0x90]), [true]);
    let to = 0x1000u32.wrapping_sub(0x1105).to_le_bytes();
    assert_eq!(ran(&[&[0xE8][..], &to].concat()), [false]);
    assert_eq!(ran(&[0xFF, 0xD0]), [false]);
}

#[test]
fn functions_and_their_blocks_are_found_without_running_anything() {
    let game = game();
    let shown = Shown::file(&game);
    let facts = know::facts(&shown.snap, Some(&shown.image), Arch::X64, None, &Options::default(), None, &Token::default());
    assert_eq!(&facts.starts[..], [LIKES + 0x1000, LIKES + 0x1100], "the unwind table says so");
    let k = know::assemble(shown.snap.len(), Some(&shown.image), Arch::X64, &facts, None, &Project::default());
    assert_eq!(learn::starts(&k, &shown.image), [0x1000, 0x1100].map(|o| Place::Address(LIKES + o)));
    let mut arm = (*shown.image).clone();
    arm.arch = Arch::Arm64;
    assert!(learn::starts(&k, &arm).is_empty(), "programs for other processors are not debugged");
    // 1000 ends with a branch to its last instruction, which begins a block of its own.
    assert_eq!(learn::blocks(&shown.snap, &shown.image, LIKES + 0x1000), [0x18]);
    // test ecx,ecx; je +2; xor eax,eax; jmp -8 (to the test); ret
    let looping = Shown::file(&game.clone().patched(0x1100, &[0x85, 0xC9, 0x74, 0x04, 0x33, 0xC0, 0xEB, 0xF8, 0xC3]));
    let mut b = learn::blocks(&looping.snap, &looping.image, LIKES + 0x1100);
    b.sort_unstable();
    assert_eq!(b, [4, 8]);

    // In the memory of the program they are where it was loaded.
    let module: Module = game.module();
    let regions = [Region { range: game.base..game.base + SIZE as u64, kind: RegionKind::Image, read: true, write: false, exec: true, guard: false }];
    let file = live::ModuleFacts { snap: shown.snap.clone(), image: shown.image.clone(), facts: Arc::new(facts) };
    let moved = live::facts(&live::Layout::new(&regions), &[live::Known { module, file, differs: Arc::new(Differences::default()) }]);
    assert_eq!(&moved.starts[..], [game.base + 0x1000, game.base + 0x1100]);
}

/// Libraries export tables from among their code. A byte written into one would break the program.
#[test]
fn nothing_that_may_be_data_is_marked() {
    // The loader also adds the slide to the 8 bytes at 1300.
    let shown = Shown::file(&game().patched(0x500A, &(10u16 << 12 | 0x300).to_le_bytes()));
    let export = |(name, rva): (&str, u32)| Symbol { kind: SymbolKind::Export, ..symbol(name, rva, Source::File, "") };
    let exports = [("table", 0x1300), ("middle", 0x1304), ("??_7Widget@@6B@", 0x1400), ("?limit@@3HA", 0x1410), ("?open@Widget@@QEAA_NH@Z", 0x1420), ("plain", 0x1308)];
    let image = Arc::new(shown.image.with_symbols(exports.map(export).to_vec()));
    let starts = sym::derive::starts(&sym::Code { snap: &shown.snap, image: Some(&image), arch: Arch::X64, token: &Token::default() });
    assert_eq!(starts, [0x1000, 0x1100, 0x1308, 0x1420].map(|o| LIKES + o));
}

/// Half a million names with and without fifty thousand things that were seen.
#[test]
fn what_was_seen_is_put_together_quickly() {
    const NAMES: u32 = 500_000;
    let mut image = (*Shown::file(&game()).image).clone();
    let text = image.sections.iter_mut().find(|s| s.exec).unwrap();
    text.vsize = NAMES as u64 * 16;
    // Like any program it has imports, behind its code, and names that were worked out.
    let imports = (0..500).map(|n| Symbol { kind: SymbolKind::Import, ..symbol(&format!("Import{n}"), 0x3F00_0000 + n * 8, Source::File, "kernel32.dll") }).collect();
    let (image, len) = (Arc::new(image.with_symbols(imports)), SIZE as u64);
    let names = (0..NAMES).map(|n| symbol(&format!("game::render::Pass{}::submit_draw_{n}", n % 977), 0x1000 + n * 16, Source::Debug, "void (Frame &, int)")).collect();
    let mut facts = debug(names);
    facts.found.symbols = (0..5000).map(|n| symbol(&format!("j_{n}"), 0x1004 + n * 1600, Source::Derived, "jumps there")).collect();
    // Nearly all of it is where calls went and what functions got. Few pointers have a name.
    let mut seen = Digest::default();
    for n in 0..28_000 {
        seen.targets.insert(LIKES + 0x1004 + n * 256, LIKES + 0x1000);
    }
    for n in 0..20_000 {
        // Half of them where nothing has a name yet.
        let kinds = [Kinds::TEXT, 0, Kinds::HANDLE, 0, 0, 0].map(Kinds);
        seen.args.insert(LIKES + 0x1000 + n * 400 + (n & 1) * 8, kinds);
    }
    for n in 0..2_000 {
        seen.slots.insert(LIKES + 0x4000_0000 + n * 8, Slot { name: format!("Export{n}"), file: "kernel32.dll".into() });
    }
    assert_eq!(seen.targets.len() + seen.args.len() + seen.slots.len(), 50_000);
    let project = Project::default();
    let time = |seen: Option<&Digest>| {
        let began = Instant::now();
        let k = know::assemble(len, Some(&image), Arch::X64, &facts, seen, &project);
        let took = began.elapsed();
        assert!(k.image.as_ref().unwrap().symbols.len() >= NAMES as usize && k.sigs.len() == if seen.is_some() { 10_000 } else { 0 });
        took
    };
    // By turns, and the best of each, so that other work on the computer hits both or neither. While
    // it is busy, the best takes longer to come by.
    let (mut without, mut with) = (Duration::MAX, Duration::MAX);
    // A tenth, and one turn of somebody else on the processor.
    let enough = |without: Duration| without.mul_f64(1.1) + Duration::from_millis(20);
    for n in 0..40 {
        without = without.min(time(None));
        with = with.min(time(Some(&seen)));
        if n >= 4 && with <= enough(without) {
            break;
        }
    }
    println!("{without:?} without, {with:?} with 50,000 facts");
    assert!(with <= enough(without), "{with:?} instead of {without:?}");
}
