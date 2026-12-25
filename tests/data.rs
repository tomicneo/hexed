//! Finding values, whose memory it is, and types from use, on a real program.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use common::*;
use hexed::{
    core::{buffer::Buffer, jobs::Token, narrow::{Keep, Narrow, Seek, form}, search::Mode},
    dbg::{Batch, Breakpoint, Command as Do, Entry, Place, SharedMemory, Spot, Then, Trigger, View, What, journal::Journal, moment::Moment},
    re::{disasm::{self, disassemble}, evidence::Evidence, heap::{self, Block}, image, know::Knowledge, seen::{Kinds, Store}, shape::{self, Way}, types::{Types, parse, read, win32}},
    ui::{App, commands::Cmd, doc::{Action, Doc}, panes::View as Shown, shape_ui},
};
use eframe::egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use std::{collections::{HashMap, HashSet}, sync::{Arc, LazyLock}, time::Instant};

static PROGRAMS: LazyLock<[Option<Fixture>; 2]> = LazyLock::new(|| [64, 32].map(|bits| build("data", bits)));

/// Run a check on both kinds of program.
fn each(check: impl Fn(&Fixture, usize)) {
    for (f, ptr) in PROGRAMS.iter().zip([8, 4]) {
        match f {
            Some(f) => check(f, ptr),
            None => eprintln!("NOT TESTED: programs with pointers of {ptr} bytes, because there is no compiler for them"),
        }
    }
}

fn stopping(f: &Fixture, what: &str) -> Run {
    Run::new(f, what, vec![Breakpoint::at(f.at("marker"))])
}

fn pointer(r: &Run, va: u64, ptr: usize) -> u64 {
    let mut b = [0; 8];
    assert_eq!(r.session.memory().read(va, &mut b[..ptr]), ptr);
    u64::from_le_bytes(b)
}

/// Ask something of a program that stands still.
fn asked<T>(v: &Arc<View>, memory: SharedMemory, journal: &Journal, f: impl FnOnce(&Evidence) -> T) -> T {
    let (know, buffer, store) = (Knowledge::default(), Buffer::from_vec(vec![]), Store::default());
    let moment = Moment::now(v.clone(), memory);
    f(&Evidence { know: &know, image: None, snap: buffer.view(), slide: 0, moment: Some(&moment), modules: &v.modules, journal, recording: None, store: &store })
}

/// Two hundred thousand other values begin the same, and each does something else at least once.
#[test]
fn four_rounds_leave_one_address_among_200_mb() {
    each(|f, ptr| {
        let r = stopping(f, "narrow");
        let v = r.first();
        let players = address(&v, &f.at("players"));
        let chosen = u32::from_le_bytes(r.read(address(&v, &f.at("chosen")))) as u64;
        let layout: [u8; 40] = r.read(address(&v, &f.at("layout")));
        let health = pointer(&r, players + chosen * ptr as u64, ptr) + u32::from_le_bytes(layout[8..12].try_into().unwrap()) as u64;

        let (t, start) = (Token::default(), Instant::now());
        let size: u64 = v.regions.iter().filter(|r| r.read && r.write && !r.guard).map(|r| r.range.end - r.range.start).sum();
        assert!(size > 200 << 20);
        let mut n = Narrow::start(&Seek::Number("100".into()), &v.regions, r.session.memory(), &t);
        println!("{ptr} bytes: {} places in {} MB after {:?}", n.len(), size >> 20, start.elapsed());
        assert!(n.len() > 3_000_000 && !n.cut());
        assert_eq!(t.progress(), Some(1.0));
        for keep in [Keep::Less, Keep::Same, Keep::Less, Keep::More] {
            r.next(Do::Continue);
            let start = Instant::now();
            n = n.keep(keep, r.session.memory(), &t);
            println!("{ptr} bytes: {keep:?} leaves {} after {:?}", n.len(), start.elapsed());
        }
        let left = n.get(0..n.len());
        assert_eq!(left.iter().map(|l| (l.va, l.form)).collect::<Vec<_>>(), [(health, form::INT)], "{ptr}");
        assert_eq!(left[0].value, 100 - 7 - 9 + 6);
        assert_eq!(r.finish(), 7);
    });
}

/// Once started by the debugger, for which Windows adds to every block, and once found running.
#[test]
fn heaps_say_whose_memory_it_is() {
    each(|f, ptr| {
        let r = stopping(f, "heaps");
        let seen = heaps(f, &r, ptr);
        println!("{ptr} bytes, started: {seen:?}");
        assert_eq!(r.finish(), 8);
        let child = undebugged(f, "wait");
        let r = Run::attach(child.0.id(), vec![]);
        let seen = heaps(f, &r, ptr);
        println!("{ptr} bytes, found running: {seen:?}");
        if !seen.contains_key(&2) {
            assert_eq!(ptr, 4, "there was no segment heap");
            println!("NOT TESTED: a segment heap with pointers of 4 bytes, because Windows gave an NT heap instead");
        }
        r.set(Do::Write(address(&r.first(), &f.at("go_on")), vec![1]));
        assert_eq!(r.finish(), 8);
    });
}

fn heaps(f: &Fixture, r: &Run, ptr: usize) -> HashMap<u64, u32> {
    let v = r.first();
    let count = u32::from_le_bytes(r.read(address(&v, &f.at("count")))) as u64;
    let at = address(&v, &f.at("blocks"));
    let blocks: Vec<[u64; 3]> = (0..count).map(|i| [0, 1, 2].map(|k| pointer(r, at + (i * 3 + k) * ptr as u64, ptr))).collect();
    let mut seen: HashMap<u64, u32> = HashMap::new();
    blocks.iter().for_each(|b| *seen.entry(b[2]).or_default() += 1);
    // What a logged call returned is known in any heap.
    let logged = blocks.iter().find(|b| b[2] == 2 && b[1] > 100).copied();
    let mut journal = Journal::default();
    if let Some([start, size, _]) = logged {
        let entry = |seq, what| Entry::of(seq, Spot::bare(0), what);
        let mut args = [0; 6];
        args[2] = size;
        let call = What::Call { to: Spot::bare(0), name: Some("ntdll.dll!RtlAllocateHeap".into()), args, kinds: Default::default(), texts: Box::new([]) };
        journal.push(&Batch { entries: vec![entry(0, call), entry(1, What::Return { call: 0, value: start, kind: Kinds::UNKNOWN, error: 0 })], ..Default::default() });
    }
    asked(&v, r.session.memory(), &journal, |ev| {
        let mut wrong = vec![];
        for b @ &[start, size, state] in &blocks {
            for va in [start, start + size / 2, start + size.saturating_sub(1)] {
                let got = heap::whose(ev, va);
                let right = match (state, got) {
                    (0, Some(Block::In { start: s, size: n, free: false })) => (s, n) == (start, size),
                    // What is free does not say how much was asked for.
                    (1, Some(Block::In { start: s, size: n, free: true })) => s <= start && s + n >= start + size,
                    (2, got) if logged == Some(*b) => got == Some(Block::In { start, size, free: false }),
                    (2, got) => got == Some(Block::Unknown),
                    (3, Some(Block::In { .. })) => true,
                    _ => false,
                };
                if !right {
                    wrong.push(format!("{start:X} {size} state {state} at {va:X}: {got:X?}"));
                }
            }
        }
        // Hardly any was given to somebody else, or freed blocks would not be tested.
        assert!(seen[&1] > 300, "{seen:?}");
        assert!(wrong.is_empty(), "{ptr}: {} of {count} wrong\n{}", wrong.len(), wrong[..wrong.len().min(40)].join("\n"));
        assert_eq!(heap::whose(ev, at), None, "a global is in no heap");
        // All others of one size, and none that is free.
        let found: HashSet<u64> = heap::like(ev.moment.unwrap(), 72, 100_000).into_iter().collect();
        assert!(blocks.iter().filter(|b| b[1] == 72).all(|b| found.contains(&b[0]) == (b[2] == 0) || b[2] == 3));
        assert_eq!(heap::like(ev.moment.unwrap(), 72, 10).len(), 10);
        // Of places inside blocks only those stay whose block is in use.
        let mut places: Vec<u64> = blocks.iter().filter(|b| b[1] >= 16).map(|b| b[0] + b[1] / 2).collect();
        places.sort_unstable();
        heap::living(ev.moment.unwrap(), &mut places);
        let living: HashSet<u64> = places.into_iter().collect();
        assert!(blocks.iter().filter(|b| b[1] >= 16 && b[2] < 3).all(|b| living.contains(&(b[0] + b[1] / 2)) == (b[2] != 1)));
    });
    seen
}

/// What the program says about its own structure.
fn layout(f: &Fixture) -> Vec<u32> {
    let snap = Buffer::open(&f.path).unwrap().snapshot();
    let image = image::parse(&snap.all()).unwrap();
    let at = image.va_to_offset(image.base + f.exports["layout"]).unwrap();
    snap.slice(at..at + 40).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
}

#[test]
fn the_struct_from_use_is_the_real_one() {
    each(|f, ptr| {
        let snap = Buffer::open(&f.path).unwrap().snapshot();
        let image = image::parse(&snap.all()).unwrap();
        let types = Types { libs: vec![win32::lib(ptr as u8)] };
        let [id, speed, health, armor, level, x, target, on_hit, scores, size] = layout(f)[..] else { panic!() };
        let turn = image.base + f.exports["turn"];
        let (found, held) = shape::follow(&snap, &image, turn, 0);
        assert_eq!(found, shape::reached(&snap, &image, turn, 0));
        let draft = shape::from_uses(&[], &found, Some(size), &types);
        println!("{}{:#?}", draft.source, draft.unsure);
        let lib = parse::c("Yours", &draft.source, ptr as u8, &types).unwrap();
        let def = lib.defs.last().unwrap();
        assert_eq!(def.size as u32, size, "{ptr}");
        let mut types = types;
        types.libs.insert(0, lib.into());
        let field = |at: u32| {
            let p = read::place(&types, &parse::expr("Object", &types).unwrap(), 0, at as u64).unwrap();
            (p.path.clone(), (p.range.end - p.range.start) as u32, read::name(&p.ty))
        };
        let p = ptr as u32;
        for (at, size, ty) in [(0, p, "void**"), (id, 4, "int32_t"), (speed, 4, "float"), (health, 4, "int32_t"), (armor, 2, "WORD"), (level, 1, "BYTE"), (x, 8, "double"), (target, p, "void*"), (scores, 4, "int32_t")] {
            let (name, n, is) = field(at);
            assert!(name.ends_with(&format!("_{at:X}")) || at == 0 && name == "vtable" || name.starts_with(&format!("field_{at:X}[0]")), "{ptr}: {name} at {at:X}");
            assert_eq!((n, is.replace(' ', "").as_str()), (size, ty), "{ptr}: {name}");
        }
        assert!(field(on_hit).0.starts_with("call_"), "{ptr}: {:?}", field(on_hit));
        assert_eq!(field(scores + 12).0, format!("field_{scores:X}[3]"), "{ptr}");
        // The functions it is handed to hold it as well.
        for name in ["turn", "hurt", "walk"] {
            assert!(held.keys().any(|k| k.0 == image.base + f.exports[name]), "{ptr}: {name}");
        }
        // One instruction somewhere inside is enough to find the rest.
        let writer = found.iter().find(|t| t.offset == health && t.write).unwrap();
        let (register, by) = shape::base(&snap, &image, writer.at).unwrap();
        assert_eq!(by, health as i64);
        let alone = shape::around(&snap, &image, writer.at, register);
        assert!(alone.0.iter().any(|t| t.offset == on_hit && !t.write), "{ptr}: {alone:?}");
    });
}

/// Arrays of structures have the distance between their elements, and their fields inside.
#[test]
fn arrays_of_structures_are_the_real_ones() {
    each(|f, ptr| {
        let snap = Buffer::open(&f.path).unwrap().snapshot();
        let image = image::parse(&snap.all()).unwrap();
        let types = Types { libs: vec![win32::lib(ptr as u8)] };
        let at = image.va_to_offset(image.base + f.exports["bag"]).unwrap();
        let [items, tags, tail, bigs, last, size] = *snap.slice(at..at + 24).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>() else { panic!() };
        let of = |names: &[&str]| {
            let found: Vec<_> = names.iter().flat_map(|n| shape::reached(&snap, &image, image.base + f.exports[*n], 0)).collect();
            let draft = shape::from_uses(&[], &found, Some(size), &types);
            println!("{ptr} bytes, {names:?}\n{}{:#?}", draft.source, draft.unsure);
            let lib = parse::c("Yours", &draft.source, ptr as u8, &types).unwrap();
            assert_eq!(lib.defs.last().unwrap().size as u32, size);
            let types = Types { libs: vec![Arc::new(lib), types.libs[0].clone()] };
            move |at: u32| read::place(&types, &parse::expr("Object", &types).unwrap(), 0, at as u64).map(|p| p.path).unwrap_or_default()
        };
        let all = of(&["item_ids", "item_values", "tagged", "big", "second"]);
        for i in 0..8 {
            assert_eq!(all(items + i * 8), format!("field_{items:X}[{i}].field_0"));
            assert_eq!(all(items + i * 8 + 4), format!("field_{items:X}[{i}].field_4"));
        }
        for i in 0..4 {
            assert_eq!(all(bigs + i * 20 + 8), format!("field_{bigs:X}[{i}].field_8"));
        }
        assert_eq!([all(tags + 6), all(tail), all(last)], [format!("field_{tags:X}[3]"), format!("field_{tail:X}"), format!("field_{last:X}")]);
        // What is known from one function alone has the right distance too.
        let alone = of(&["item_ids"]);
        assert_eq!(alone(items + 24), format!("field_{items:X}[3].field_0"));
    });
}

/// Wherever the cursor is in a function, it is the object that is followed and neither a number
/// beside it nor the stack.
#[test]
fn every_instruction_leads_to_its_object() {
    each(|f, ptr| {
        let snap = Buffer::open(&f.path).unwrap().snapshot();
        let image = Arc::new(image::parse(&snap.all()).unwrap());
        let turn = image.base + f.exports["turn"];
        let health = layout(f)[2];
        let found = shape::reached(&snap, &image, turn, 0);
        let (mut several, mut stack, mut fetched) = (0, 0, 0);
        assert!(shape::begins(&snap, &image, turn));
        for i in disassemble(&snap, Some(&image), disasm::Mode { arch: image.arch, thumb: false }, image.va_to_offset(turn).unwrap(), 80) {
            let text = i.text();
            let way = shape::through(&snap, &image, i.va);
            let leads = |w: Way| shape::around(&snap, &image, w.from, w.register).0.iter().any(|t| t.offset == health && t.write);
            assert!(i.va == turn || !shape::begins(&snap, &image, i.va), "{text}");
            if found.iter().any(|t| t.at == i.va && t.kind.has(shape::ARRAY)) {
                several += 1;
                assert!(way.is_some_and(leads), "{ptr}: {text} {way:?}");
            } else if text.contains("[rsp") || text.contains("[esp") {
                stack += 1;
                let loads = text.starts_with("mov ") && !text.split(',').next().unwrap().contains('[');
                assert!(way.is_none_or(|w| loads && w.from > i.va && w.slot.is_some()), "{ptr}: {text} {way:?}");
                // Fetching the first parameter leads to the object.
                fetched += way.is_some_and(leads) as usize;
            }
            if text.starts_with("ret") {
                break;
            }
        }
        // With 64 bits everything has a register here.
        assert!(several > 0 && (ptr == 8 || stack > fetched && fetched > 0), "{ptr}: {several} {stack} {fetched}");
    });
}

// ---- in the window

struct Window(Harness<'static, App>);

impl Window {
    /// The program is open as a file and stands at the first of these places.
    fn launch(f: &Fixture, arguments: &str, at: &str) -> Self {
        let mut h = Harness::builder().with_size(vec2(1500.0, 940.0)).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
        h.state_mut().add(Buffer::open(&f.path).unwrap());
        let mut w = Self(h);
        w.settle();
        w.act(Action::Stop { places: vec![(f.at(at), Trigger::Execute)], then: Then::Stop });
        w.act(Action::Launch(launch(f, arguments)));
        w.until("the breakpoint", |w| w.0.state().debug.view().is_some_and(|v| v.stopped() || !v.alive()));
        w.settle();
        w
    }
    fn doc(&self) -> &Doc {
        self.0.state().doc().unwrap()
    }
    fn view(&self) -> Arc<View> {
        self.0.state().debug.view().unwrap()
    }
    fn left(&self) -> usize {
        self.doc().narrow.left.as_ref().map_or(0, |n| n.len())
    }
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < LIMIT, "never happened: {what}\n{:#?}", self.0.state().messages());
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.0.step();
        }
    }
    #[track_caller]
    fn settle(&mut self) {
        self.0.run_steps(20);
        self.until("background work is done", |w| !w.0.state().busy() && !w.doc().narrow.stale() && w.doc().narrow.learning.is_none());
        self.0.run_steps(20);
    }
    fn act(&mut self, a: Action) {
        let ctx = self.0.ctx.clone();
        self.0.state_mut().act(&ctx, a);
        self.0.run_steps(3);
    }
    fn search(&mut self, query: &str) {
        self.act(Action::Reveal(Shown::Search));
        let now = self.0.ctx.input(|i| i.time);
        let i = self.0.state().active;
        let s = &mut self.0.state_mut().docs[i].search;
        (s.mode, s.query, s.dirty_at) = (Mode::Value, query.into(), Some(now));
        self.settle();
    }
    fn end(mut self) {
        self.act(Action::Run(Cmd::DebugStop));
        self.until("the end", |w| w.0.state().debug.view().is_none_or(|v| !v.alive()));
    }
}

/// What a program allocates while it runs is searched without stopping it, and can be watched.
#[test]
fn memory_made_since_the_last_stop_is_searched() {
    each(|f, ptr| {
        let mut w = Window::launch(f, "late", "marker");
        let made = address(&w.view(), &f.at("count"));
        w.act(Action::Run(Cmd::DebugRun));
        w.until("memory was made", |w| {
            let mut b = [0];
            w.0.state().debug.memory().unwrap().read(made, &mut b) == 1 && b[0] == 1
        });
        assert!(!w.view().stopped());
        w.search("7654321");
        assert!(!w.view().stopped());
        assert_eq!(w.left(), 1000, "{ptr}");
        assert!(w.0.query_all_by_label_contains("Value at ").count() > 5);
        let first = w.doc().narrow.left.as_ref().unwrap().get(0..1)[0];
        let app = w.0.state();
        let stop = shape_ui::watch(&app.debug.look(), &first, 4);
        assert!(matches!(stop, Some(Action::Stop { places, .. }) if places == [(Place::Address(first.va), Trigger::Write(4))]));
        // Once it stands they have their place in the document.
        let before = w.view().stop;
        w.act(Action::Run(Cmd::DebugPause));
        w.until("the pause", |w| w.view().stop > before);
        w.settle();
        assert_eq!((w.left(), w.doc().search.matches.len()), (1000, 1000), "{ptr}");
        w.end();
    });
}

/// From the parameter of a function to its type, and to the others that are in use: none of the
/// instructions and copies that have the address of the table, and no freed ones.
#[test]
fn others_like_this_are_objects() {
    each(|f, ptr| {
        let mut w = Window::launch(f, "kin", "turn");
        let v = w.view();
        let (memory, table) = (w.0.state().debug.memory().unwrap(), address(&v, &f.at("players")));
        let read = |i: u64| {
            let mut b = [0; 8];
            assert_eq!(memory.read(table + i * ptr as u64, &mut b[..ptr]), ptr);
            u64::from_le_bytes(b)
        };
        let mut real: Vec<u64> = (0..2000).filter(|i| i % 7 != 0).map(read).filter(|p| *p != 0).collect();
        real.sort_unstable();
        w.act(Action::Run(Cmd::TypeFromUse));
        w.settle();
        let o = w.doc().narrow.object.as_ref().expect("a type");
        assert_eq!((o.at, o.size), (Some(read(2)), Some(layout(f)[9] as u64)), "{ptr}");
        w.0.get_by_label("Others like this").click();
        w.settle();
        let left: Vec<u64> = w.doc().narrow.left.as_ref().unwrap().get(0..5000).iter().map(|l| l.va).collect();
        let odd: Vec<String> = left.iter().filter(|va| real.binary_search(va).is_err()).map(|va| format!("{va:X}")).collect();
        assert_eq!((left.len(), odd), (real.len(), vec![]), "{ptr}");
        w.end();
    });
}
