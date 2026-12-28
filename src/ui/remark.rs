//! What hexed says beside an instruction: what was noted, logged or seen there, or what follows from
//! the file. One remark at most, the first that there is. The rest is on the card.
//!
//! Everything here is worked out once for the rows on screen, and again when something new is known.
use crate::{
    dbg::{Entry, What, journal, moment::When},
    re::{
        call::{self, Conv},
        disasm::{self, Flow, Insn, Mode, Tok, x86_target},
        eval::{self, Goes, Naming},
        evidence::Evidence,
        image::{Arch, Image},
        phrase::{Link, Tone, WHOLE, Word, plain},
        seen::{Code, Data, Kinds, Seen, To, Use},
        shape,
        types::{Type, read, win32},
    },
    ui::{doc::Doc, look::Look, parts::{self, Part, Same}, widgets::commas},
};
use eframe::egui::{Id, Pos2};
use iced_x86::{Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};
use std::{collections::HashMap, ops::Range, sync::Arc};

/// Kept with the document, as `Doc::rows`.
#[derive(Default)]
pub struct State {
    key: Option<Key>,
    /// By offset.
    rows: HashMap<u64, Row>,
    /// By where a function begins, as long as the code is the same.
    frames: HashMap<u64, Frame>,
    /// What lights up wherever it is used, and the function it was clicked in.
    pub(super) lit: Option<(Option<u64>, Same)>,
    pub(super) calm: Calm,
    /// The listing that had the keyboard before the pointer was pressed, so it keeps it.
    pub(super) keyed: Option<Id>,
    /// The part that was clicked in the instruction at the cursor, as something to watch, and the listing that
    /// has the keyboard.
    pub(super) value: Option<(Id, String)>,
    pub(super) rewrite: Option<Rewrite>,
    /// What ran, for the file map, and what it was made from.
    pub(super) ran: ((u64, u64), Arc<[Range<u64>]>),
}

/// No block is taken to be longer than this, whatever follows it.
const LONGEST: u32 = 0x400;

/// What rows are made from: the document's revision, generation and how it is read, its next instruction,
/// the moment, what was seen and what is guessed, the journal and the recording.
type Key = ((u64, u64, Mode), Option<u64>, Option<(When, u64, u64, usize)>, (u64, u64), (u32, Option<u64>), Option<usize>);

/// Where the stack pointer and the frame pointer are, counted from the stack pointer at the function's start:
/// from each of these addresses to the next. `None` is somewhere else, or nobody knows.
type Frame = Vec<(u64, [Option<i32>; 2])>;

/// When the program last moved, so that a storm of stops is shown without a storm of motion.
#[derive(Clone, Copy, Default)]
pub(super) struct Calm {
    stop: Option<(When, u64)>,
    at: f64,
    /// This stop came right after another.
    pub quick: bool,
    /// Where the pointer was. A card opens for whoever points, not for code that moves under the pointer.
    pub pointer: Option<Pos2>,
}

impl Calm {
    const QUICK: f64 = 0.15;

    pub fn stopped(&mut self, stop: Option<(When, u64)>, now: f64, pointer: Option<Pos2>) {
        if self.stop != stop {
            (self.quick, self.stop, self.at, self.pointer) = (now - self.at < Self::QUICK, stop, now, pointer);
        }
    }
}

/// An instruction that is being typed anew in its row.
pub(super) struct Rewrite {
    pub at: u64,
    pub text: String,
    /// It covers more than the one that was there, and the user has been told.
    pub told: bool,
    /// The one listing that shows it. `None` until the one that was asked is drawn.
    pub pane: Option<Id>,
    /// Its field is there.
    pub open: bool,
}

/// A row of the listing as it is drawn.
pub(super) struct Row {
    /// The instruction with what is known put into it. `Insn::text` is the form to copy and to say.
    pub tokens: Vec<(Tok, String)>,
    pub parts: Arc<[Part]>,
    /// Where it was seen to go, and the characters that name this if the instruction itself does not.
    pub leads: Option<(Range<usize>, u64)>,
    pub remark: Option<Remark>,
    /// Of the instruction the program is at: what it will do, and whether it will jump.
    pub sentence: Vec<Word>,
    pub goes: Option<bool>,
    /// And where to, if it is a jump.
    pub to: Option<u64>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Remark {
    pub words: Vec<Word>,
    /// Lines for the card.
    pub more: Vec<String>,
    /// Text for "Keep as note".
    pub keep: Option<String>,
}

fn jumps(goes: Goes) -> Option<bool> {
    match goes {
        Goes::Jumps { .. } => Some(true),
        Goes::Falls => Some(false),
        _ => None,
    }
}

/// Whether a branch that the program is at will jump, if that is certain.
pub(super) fn outcome(ev: &Evidence, i: &Insn) -> Option<bool> {
    let read = eval::read(&bytes(ev, i), i.va.wrapping_add(ev.slide), ev.bits(), ev.moment?, ev).filter(|_| i.flow == Flow::Cond)?;
    jumps(read.goes)
}

impl State {
    /// Forget the rows if anything they were made from is another. Once a frame.
    pub(super) fn keep(&mut self, ev: &Evidence, doc: &Doc) {
        let moment = ev.moment.map(|m| (m.when, m.view.stop, m.view.revision, m.frame));
        let last = ev.journal.row(ev.journal.len().wrapping_sub(1)).map(|e| e.seq);
        let code = (doc.revision, doc.buffer.generation, doc.mode());
        if self.key.is_none_or(|k| k.0 != code) {
            self.frames.clear();
        }
        let key = Some((code, doc.next, moment, (version(ev), ev.know.guesses.read().unwrap().turn), (ev.journal.run, last), ev.recording.map(|r| std::ptr::from_ref(r) as usize)));
        if self.key != key {
            (self.key, self.rows) = (key, HashMap::new());
        }
    }

    /// `next`: the program goes on with this instruction, at the moment that is looked at.
    pub(super) fn row(&mut self, ev: &Evidence, i: &Insn, next: bool) -> &Row {
        self.rows.entry(i.offset).or_insert_with(|| {
            let (tokens, leads) = written(ev, i, &mut self.frames);
            let r = ev.moment.filter(|_| next).and_then(|m| eval::read(&bytes(ev, i), i.va.wrapping_add(ev.slide), ev.bits(), m, ev));
            let goes = r.as_ref().filter(|_| i.flow == Flow::Cond).and_then(|r| jumps(r.goes));
            let to = r.as_ref().and_then(|r| if let Goes::Jumps { to } = r.goes { to } else { None }).map(|to| to.wrapping_sub(ev.slide));
            Row { parts: parts::of(&tokens), tokens, leads, remark: of(ev, i, next), sentence: r.map_or(vec![], |r| r.sentence), goes, to }
        })
    }

    /// Where the stack and the frame pointer are at an address of a function, counted from its beginning.
    pub(super) fn pointers(&mut self, ev: &Evidence, function: u64, va: u64) -> [Option<i32>; 2] {
        let f = self.frames.entry(function).or_insert_with(|| frame(ev, function));
        f.partition_point(|f| f.0 <= va).checked_sub(1).map_or([None; 2], |n| f[n].1)
    }

    /// Where the jump at this offset leads: what it is about to do before what it did.
    pub(super) fn way(&self, offset: u64) -> Option<u64> {
        self.rows.get(&offset)?.to.or(self.target(offset))
    }

    /// Where the instruction at this offset was seen to go, for commands that follow it.
    pub fn target(&self, offset: u64) -> Option<u64> {
        self.rows.get(&offset)?.leads.as_ref().map(|l| l.1)
    }
}

/// Whether the program is at this instruction in the moment looked at.
pub(super) fn is_next(ev: &Evidence, i: &Insn) -> bool {
    ev.moment.and_then(|m| m.view.ip()) == Some(i.va.wrapping_add(ev.slide))
}

/// Goes up with everything that is seen in the document's file, or in any module of the program.
pub(super) fn version(ev: &Evidence) -> u64 {
    let of = |b| ev.store.get(b).map_or(0, |s| s.version + 1);
    match ev.image.and_then(|i| i.build.as_ref()) {
        Some(b) => of(b),
        None => ev.modules.iter().filter_map(|m| m.build.as_ref()).map(of).sum(),
    }
}

/// The parts of the file that ran, in order.
pub(super) fn ran(doc: &mut Doc, look: &Look) -> Arc<[Range<u64>]> {
    let ev = look.on(doc);
    let key = (version(&ev), doc.revision);
    if doc.rows.ran.0 != key {
        let found = blocks(&ev).into();
        doc.rows.ran = (key, found);
    }
    doc.rows.ran.1.clone()
}

/// Each from where it was marked to the next mark, which is where the next one begins.
fn blocks(ev: &Evidence) -> Vec<Range<u64>> {
    let Some(image) = ev.image else { return vec![] };
    let homes = match &image.build {
        Some(b) => vec![(b, image.base)],
        None => ev.modules.iter().filter_map(|m| Some((m.build.as_ref()?, m.base.wrapping_sub(ev.slide)))).collect(),
    };
    let mut out: Vec<Range<u64>> = vec![];
    for (build, base) in homes {
        let Some(seen) = ev.store.get(build) else { continue };
        let mut next = seen.marks.keys().skip(1);
        for (&rva, m) in &seen.marks {
            let end = next.next().copied().unwrap_or(u32::MAX).min(rva.saturating_add(LONGEST));
            if m.ran != 0 && let Some(at) = image.va_to_offset(base.wrapping_add(rva as u64)) {
                out.push(at..at + (end - rva) as u64);
            }
        }
    }
    out.sort_by_key(|r| r.start);
    out
}

/// Where the function around an address begins, as far as names tell.
pub(super) fn began(image: &Image, va: u64) -> Option<u64> {
    let start = image.named_before(va)?.0;
    (start >= image.section_of(va)?.va).then_some(start)
}

pub(super) fn bytes(ev: &Evidence, i: &Insn) -> Vec<u8> {
    ev.snap.slice(i.offset..i.offset + i.len).into_owned()
}

/// At the address the program has it at. `None` for processors that iced does not know.
pub(super) fn decoded(ev: &Evidence, i: &Insn) -> Option<Instruction> {
    ev.image.filter(|m| matches!(m.arch, Arch::X64 | Arch::X86))?;
    let d = Decoder::with_ip(ev.bits(), &bytes(ev, i), i.va.wrapping_add(ev.slide), DecoderOptions::NONE).decode();
    (!d.is_invalid()).then_some(d)
}

// ---------------------------------------------------------------- The instruction

/// The instruction with fields, stack slots and seen targets by their names, and without what goes
/// without saying.
fn written(ev: &Evidence, i: &Insn, frames: &mut HashMap<u64, Frame>) -> (Vec<(Tok, String)>, Option<(Range<usize>, u64)>) {
    let mut out = i.tokens.clone();
    let Some(d) = decoded(ev, i) else { return (out, None) };
    if let Some((name, tok)) = place(ev, i.va, &d, frames) {
        put_name(&mut out, name, tok);
    }
    if !d.is_call_near_indirect() && !d.is_jmp_near_indirect() {
        return (out, None);
    }
    let size = if ev.bits() == 64 { "qword ptr " } else { "dword ptr " };
    for t in out.iter_mut().filter(|t| t.0 == Tok::Text) {
        t.1 = t.1.replace(size, "");
    }
    let Some((name, va, others)) = ev.code(i.va).and_then(|(s, c)| went(ev, s, c)) else { return (out, None) };
    // An import says already what it leads to.
    if out.iter().any(|t| t.0 == Tok::Name && t.1.contains(bare(&name))) {
        return (out, va.map(|va| (0..0, va)));
    }
    let from = out.iter().map(|t| t.1.chars().count()).sum::<usize>() + 3;
    let leads = va.map(|va| (from..from + name.chars().count(), va));
    out.extend([(Tok::Text, " → ".into()), (Tok::Name, name)]);
    if others > 0 {
        out.push((Tok::Text, format!(" +{others}")));
    }
    (out, leads)
}

fn bare(name: &str) -> &str {
    name.rsplit_once('!').map_or(name, |n| n.1)
}

/// `[rbx+0x18]` becomes `[rbx+Player.health]`.
fn put_name(tokens: &mut Vec<(Tok, String)>, name: String, tok: Tok) {
    let Some(at) = tokens.iter().position(|t| t.0 == Tok::Text && t.1.ends_with('[')).map(|n| n + 2) else { return };
    let (after, number) = (tokens.get(at).map(|t| t.1.clone()), tokens.get(at + 1).is_some_and(|t| t.0 == Tok::Number));
    let there = match after.as_deref() {
        Some("+" | "-") if number => at..at + 2,
        Some(t) if t.starts_with(']') => at..at,
        _ => return,
    };
    tokens.splice(there, [(Tok::Text, "+".into()), (tok, name)]);
}

/// The field or stack slot that the operand in memory is, if one register and a number lead there. What
/// only the pseudocode says is no name yet, and as quiet as other text.
fn place(ev: &Evidence, va: u64, d: &Instruction, frames: &mut HashMap<u64, Frame>) -> Option<(String, Tok)> {
    let base = d.memory_base();
    if !d.op_kinds().any(|k| k == OpKind::Memory) || !base.is_gpr() || d.memory_index() != Register::None {
        return None;
    }
    let by = d.memory_displacement64();
    let by = if base.size() == 8 { by as i64 } else { by as i32 as i64 };
    if let Some(f) = ev.field(d.ip(), base.number() as u8, by) {
        return Some((f, Tok::Name));
    }
    // All of what was seen has to agree, or the name is that of only one of several.
    let seen = ev.code(va).and_then(|(_, c)| if let [u] = &c.uses[..] { Some(&u.data).filter(|_| !c.more_uses) } else { None });
    if let Some(Data::Field(ty, at)) = seen {
        return Some((field(ev, ty, *at).unwrap_or_else(|| format!("{ty}+{at:X}")), Tok::Name));
    }
    let function = began(ev.image?, va)?;
    let guesses = ev.know.guesses.read().unwrap();
    if let Some((ty, at)) = guesses.field(function, va, by) {
        return Some((field(ev, ty, at)?, Tok::Text));
    }
    let any = guesses.has_slots(function) || ev.know.locals.is_some() || ev.know.slots.range((function, i32::MIN)..=(function, i32::MAX)).next().is_some();
    if !any {
        return None;
    }
    let at = match seen {
        Some(Data::Stack(at)) => *at,
        _ => {
            let f = frames.entry(function).or_insert_with(|| frame(ev, function));
            let [sp, bp] = f[f.partition_point(|f| f.0 <= va).checked_sub(1)?].1;
            let from = match base.full_register() {
                Register::RSP => sp,
                Register::RBP => bp,
                _ => None,
            };
            from?.checked_add(i32::try_from(by).ok()?)?
        }
    };
    ev.slot(function, at).map(|s| (s.0, Tok::Name)).or_else(|| Some((guesses.slot(function, at)?.0.to_string(), Tok::Text)))
}

/// Such as `Player.health`, by type and offset in it.
fn field(ev: &Evidence, ty: &str, at: u32) -> Option<String> {
    let p = read::place(&ev.know.types, &Type::Named(ty.into()), 0, at as u64)?;
    (!p.path.is_empty()).then(|| format!("{ty}{}{}", if p.path.starts_with(['.', '[']) { "" } else { "." }, p.path))
}

/// Where the stack pointer is at an instruction, counted from where the function began.
pub(super) fn height(ev: &Evidence, va: u64) -> Option<i32> {
    let f = frame(ev, began(ev.image?, va)?);
    f[f.partition_point(|f| f.0 <= va).checked_sub(1)?].1[0]
}

/// Follows both pointers through a function once, for all of its rows. Code behind a jump or a return goes
/// on as it was where a jump leads there, or else with the whole frame in place. A name of another variable
/// is worse than none, so whatever is not certain is not known.
fn frame(ev: &Evidence, function: u64) -> Frame {
    let Some((image, from)) = ev.image.and_then(|i| Some((i, i.va_to_offset(function)?))) else { return vec![] };
    // Longer ones are the work of a generator and have no names.
    let len = (image.named_from(function + 1).next().unwrap_or(u64::MAX) - function).min(0x10000);
    let code = ev.snap.slice(from..from + len);
    let mut info = InstructionInfoFactory::new();
    let mut out: Frame = vec![];
    let (mut now, mut whole) = ([Some(0i32), None], [Some(0i32), None]);
    // Where jumps lead, and whether what is known came from the instruction before.
    let (mut jumps, mut goes_on) = (HashMap::new(), true);
    for d in &mut Decoder::with_ip(ev.bits(), &code, function, DecoderOptions::NONE) {
        if !std::mem::replace(&mut goes_on, true) {
            now = jumps.get(&d.ip()).copied().unwrap_or(whole);
        }
        if out.last().is_none_or(|l| l.1 != now) {
            out.push((d.ip(), now));
        }
        let to = |r| d.op0_kind() == OpKind::Register && d.op0_register().full_register() == r;
        let [sp, bp] = &mut now;
        let of = |r: Register| match r.full_register() {
            Register::RSP => *sp,
            Register::RBP => *bp,
            _ => None,
        };
        let put = match d.mnemonic() {
            Mnemonic::Mov if d.op1_kind() == OpKind::Register => of(d.op1_register()),
            Mnemonic::Lea if d.memory_index() == Register::None => of(d.memory_base()).map(|n| n.wrapping_add(d.memory_displacement64() as i32)),
            _ => None,
        };
        let number = matches!(d.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64 | OpKind::Immediate8to32 | OpKind::Immediate32).then(|| d.immediate(1) as i32);
        match (d.mnemonic(), number) {
            // Whoever is called in 32-bit code may take its arguments off the stack. They are not part of the frame.
            (Mnemonic::Call, _) if ev.bits() == 32 => (*sp, whole[0]) = (sp.zip(takes(ev, image, &d)).map(|(sp, n)| sp.wrapping_add(n)), None),
            (Mnemonic::Call, _) => {}
            (Mnemonic::Leave, _) => (*sp, *bp) = (bp.map(|n| n.wrapping_add(ev.bits() as i32 / 8)), None),
            (Mnemonic::Mov | Mnemonic::Lea, _) if to(Register::RSP) => *sp = put,
            (Mnemonic::Mov | Mnemonic::Lea, _) if to(Register::RBP) => (*bp, whole[1]) = (put, put.or(whole[1])),
            (Mnemonic::Add, Some(n)) if to(Register::RSP) => *sp = sp.map(|sp| sp.wrapping_add(n)),
            (Mnemonic::Sub, Some(n)) if to(Register::RSP) => *sp = sp.map(|sp| sp.wrapping_sub(n)),
            // Further down by nobody knows how much, as when a frame is rounded, and that for all of the function.
            (Mnemonic::And | Mnemonic::Sub, _) if to(Register::RSP) => (*sp, whole[0]) = (None, None),
            _ => {
                let by = d.stack_pointer_increment();
                let all = info.info(&d).used_registers();
                let set = |r| all.iter().any(|u| u.register().full_register() == r && matches!(u.access(), OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite));
                *sp = sp.filter(|_| !to(Register::RSP) && (by != 0 || !set(Register::RSP))).map(|sp| sp.wrapping_add(by));
                *bp = bp.filter(|_| !set(Register::RBP));
            }
        }
        whole[0] = whole[0].map(|w| w.min(sp.unwrap_or(w)));
        if matches!(d.op0_kind(), OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64) && d.mnemonic() != Mnemonic::Call {
            jumps.entry(d.near_branch_target()).or_insert(now);
        }
        goes_on = !matches!(d.mnemonic(), Mnemonic::Ret | Mnemonic::Jmp);
    }
    out.push((function + code.len() as u64, [None; 2]));
    out
}

/// How much a call takes off the stack, by what is called: a function that is there to be read, or one of
/// Windows.
fn takes(ev: &Evidence, image: &Image, call: &Instruction) -> Option<i32> {
    let to = x86_target(call)?;
    if call.is_call_near() {
        return shape::takes(ev.snap, image, to)?.try_into().ok();
    }
    match ev.sig(to.wrapping_add(ev.slide))?.bits32 {
        Conv::Caller => Some(0),
        Conv::Callee(n) | Conv::Fast(n, _) => Some(n.into()),
        Conv::Unknown => None,
    }
}

/// What the stack pointer was when a function began that is at `va` now, with these two pointers.
pub(super) fn entered(ev: &Evidence, function: u64, va: u64, sp: Option<u64>, bp: Option<u64>) -> Option<u64> {
    let f = frame(ev, function);
    let [s, b] = f[f.partition_point(|f| f.0 <= va).checked_sub(1)?].1;
    let from = |at: Option<u64>, by: Option<i32>| Some(at?.wrapping_sub(by? as i64 as u64));
    from(sp, s).or_else(|| from(bp, b))
}

/// The most frequent target that was seen, its address in the document if it is there, and how many
/// others there are.
fn went(ev: &Evidence, seen: &Seen, c: &Code) -> Option<(String, Option<u64>, usize)> {
    let t = c.to.iter().max_by_key(|t| t.hits)?;
    let (name, va) = target(ev, seen, t);
    Some((name, va, c.to.len() - 1 + c.more as usize))
}

pub(super) fn target(ev: &Evidence, seen: &Seen, t: &To) -> (String, Option<u64>) {
    let va = ev.address(seen, t.build, t.rva);
    let image = ev.image.filter(|_| va.is_some());
    let exact = image.and_then(|i| i.name_at(va?)).map(String::from);
    let name = exact.or_else(|| t.name.clone()).or_else(|| image?.locate(va?)).unwrap_or_else(|| {
        let module = seen.others.get((t.build as usize).wrapping_sub(1)).map(|o| &*o.1);
        module.map_or_else(|| format!("{:X}", va.unwrap_or(t.rva as u64)), |m| format!("{m}+{:X}", t.rva))
    });
    (name, va)
}

// ---------------------------------------------------------------- The remark

/// `next`: the program goes on with this instruction.
pub fn of(ev: &Evidence, i: &Insn, next: bool) -> Option<Remark> {
    let noted = ev.know.notes.range(i.offset..i.offset + i.len).next().map(|n| vec![Word::new(n.1, Tone::Plain)]);
    let (logged, mut more) = logged(ev, i);
    let (seen, counts) = ev.code(i.va).map_or((vec![], vec![]), |(s, c)| seen(ev, i, s, c));
    more.extend(counts);
    let mut say = vec![];
    let mut keep = None;
    if let Some(n) = noted {
        say = n;
    } else {
        // Before it has run, the line in words above says all there is to say about the next one.
        let past = recorded(ev, i);
        let found = if next { [past, vec![], vec![]] } else { [past, logged, seen] };
        match found.into_iter().find(|w| !w.is_empty()) {
            Some(w) => {
                keep = Some(plain(&w));
                say = w;
            }
            // Code that happens to read as letters is no text.
            None => say.extend(i.comment.as_ref().filter(|_| !next && i.flow != Flow::Call).map(|c| Word::new(c, Tone::Text).of(whole(ev, i, c)))),
        }
    }
    (!say.is_empty() || !more.is_empty()).then_some(Remark { words: say, more, keep })
}

/// The text that an instruction leads to, if its comment is only how that begins.
fn whole(ev: &Evidence, i: &Insn, comment: &str) -> Option<String> {
    let at = ev.image?.va_to_offset(i.target?).filter(|_| comment.ends_with('…'))?;
    disasm::string_at(ev.snap, at, false, WHOLE)
}

/// What this instruction did last up to the step that is looked at. What it did only later is on the card: beside
/// the other rows it would be of another round.
fn recorded(ev: &Evidence, i: &Insn) -> Vec<Word> {
    last(ev, i).map_or(vec![], |n| made(ev, i, n))
}

/// The step in which this instruction ran last. Where the recording has led, only calls still have their results
/// beside them, like one that was stepped over.
pub(super) fn last(ev: &Evidence, i: &Insn) -> Option<usize> {
    let (r, m) = (ev.recording?, ev.moment?);
    let now = match m.when {
        When::Step(now) => now,
        When::Now if i.flow == Flow::Call && m.view.stop == r.stop() => u32::MAX,
        _ => return None,
    };
    let steps = r.at(i.va.wrapping_add(ev.slide));
    steps.partition_point(|s| *s <= now).checked_sub(1).map(|n| steps[n] as usize)
}

/// Whether something in the journal had happened at the moment that is looked at. The steps of a recording say
/// for themselves what they did.
pub(super) fn happened(ev: &Evidence, e: &Entry) -> bool {
    match ev.moment.map(|m| m.when) {
        Some(When::Stop(n)) => e.stop <= n,
        Some(When::Step(_)) => false,
        _ => true,
    }
}

/// The name of what a call goes to, as the listing has it or as it was seen.
pub(super) fn callee(ev: &Evidence, i: &Insn) -> Option<String> {
    let named = i.target.and_then(|t| ev.image?.name_at(t)).map(str::to_string);
    named.or_else(|| match &ev.code(i.va)?.1.to[..] {
        [one] => one.name.clone(),
        _ => None,
    })
}

/// The call that a step of the recording made, in the words of the log. `short` leaves only the result, which
/// takes a signature to say more than its value does.
pub(super) fn called(ev: &Evidence, i: &Insn, step: usize, short: bool) -> Option<Vec<Word>> {
    let (r, m) = (ev.recording?, ev.moment?);
    let (mut made, back) = r.call(step, m.when == When::Now, &*m.memory)?;
    let What::Call { to, name, .. } = &mut made.what else { return None };
    let to = to.address(r.modules());
    *name = callee(ev, i).map(Into::into).or(name.take()).or_else(|| ev.name(to).map(Into::into));
    let sig = name.as_deref().and_then(journal::signature).map(Arc::new).or_else(|| ev.sig(to));
    (sig.is_some() || !short).then(|| call::say(&made, back.as_ref(), sig.as_deref(), short))
}

/// What an instruction did in a step of the recording: the value it left, or the way it went.
pub(super) fn made(ev: &Evidence, i: &Insn, step: usize) -> Vec<Word> {
    let (Some(r), Some(d)) = (ev.recording, decoded(ev, i)) else { return vec![] };
    let after = (step + 1 < r.len()).then(|| r.ip(step + 1));
    if i.flow == Flow::Cond {
        return after.map_or(vec![], |ip| vec![Word::new(if ip == d.next_ip() { "not taken" } else { "taken" }, Tone::Quiet)]);
    }
    if i.flow == Flow::Call && let Some(w) = called(ev, i, step, true) {
        return w;
    }
    let size = d.op0_register().size();
    let of = |step: usize| {
        let v = r.registers(step)[d.op0_register().full_register().number()] >> if matches!(d.op0_register(), Register::AH | Register::BH | Register::CH | Register::DH) { 8 } else { 0 };
        v & u64::MAX >> (64 - 8 * size.clamp(1, 8))
    };
    let register = d.op_count() > 0 && d.op0_kind() == OpKind::Register && d.op0_register().is_gpr();
    let value = if i.flow == Flow::Call {
        r.back(step, d.next_ip()).and_then(|s| r.state(s)).map(|r| r[0])
    } else if let Some(w) = r.writes(step..step + 1).first() {
        let mut b = [0; 8];
        let n = w.new.len().min(8);
        b[..n].copy_from_slice(&w.new[..n]);
        (w.new.len() <= 8).then(|| u64::from_le_bytes(b))
    } else if register && matches!(InstructionInfoFactory::new().info(&d).op0_access(), OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite) {
        after.map(|_| of(step + 1))
    } else {
        r.reads(step).first().map(|x| x.1).or_else(|| register.then(|| of(step)))
    };
    match value {
        // As `call::shown` has it where nothing says what a function returns.
        Some(v) if i.flow == Flow::Call && [u32::MAX as u64, u64::MAX].contains(&v) => vec![Word::new("= -1", Tone::Number)],
        Some(v) => worth(ev, v),
        None => vec![],
    }
}

/// `= 1A4`, and what that is.
pub(super) fn worth(ev: &Evidence, v: u64) -> Vec<Word> {
    let mut out = vec![Word::new(format!("= {v:X}"), Tone::Number)];
    if let Some(w) = leads(ev, v) {
        out.extend([Word::new("  ", Tone::Quiet), w]);
    }
    out
}

/// What a value of the program points to, or how it reads as a plain number.
pub(super) fn leads(ev: &Evidence, v: u64) -> Option<Word> {
    if v < 0x1_0000 {
        return (v > 9).then(|| Word::new(commas(v), Tone::Quiet));
    }
    let to = |text: String, tone| Some(Word::new(text, tone).to(Link::Address(v)));
    if let Some(n) = ev.image.and_then(|i| i.name_at(v.wrapping_sub(ev.slide))) {
        return to(n.into(), Tone::Name);
    }
    let read = |long| ev.moment.and_then(|m| crate::dbg::moment::text(&|va, out| eval::Values::read(m, va, out), v, long));
    if let Some((s, more)) = read(60) {
        let say = |(s, more): (String, bool)| format!("{s:?}{}", if more { "…" } else { "" });
        let all = if more { read(WHOLE).map(say) } else { None };
        return to(say((s, more)), Tone::Text).map(|w| w.of(all));
    }
    ev.name(v).and_then(|n| to(n, Tone::Name))
}

/// The result of the last call made here, or what a breakpoint wrote, and all that is kept of them.
fn logged(ev: &Evidence, i: &Insn) -> (Vec<Word>, Vec<String>) {
    let Some(s) = ev.samples(i.va) else { return (vec![], vec![]) };
    let j = ev.journal;
    let all: Vec<&Entry> = s.now.iter().rev().filter_map(|seq| j.get(*seq)).filter(|e| happened(ev, e)).collect();
    let returned = |e: &Entry| j.returned(e.seq).filter(|e| happened(ev, e));
    let mut more: Vec<String> = all.iter().map(|e| if let What::Call { .. } = e.what { plain(&call::say(e, returned(e), None, false)) } else { j.line(e) }).collect();
    let Some(&last) = all.first() else {
        more.extend(s.last_run.iter().rev().map(|l| format!("Last run: {l}")));
        return (vec![], more);
    };
    if j.run > 1 && s.last_run.is_empty() {
        more.push("Not seen in the last run".into());
    }
    let words = match &last.what {
        What::Call { to, name, .. } => {
            let sig = name.as_deref().and_then(journal::signature).map(Arc::new).or_else(|| ev.sig(to.address(&j.modules)));
            call::say(last, returned(last), sig.as_deref(), true)
        }
        What::Logged { text, .. } => vec![Word::new(text, Tone::Text)],
        _ => vec![],
    };
    (words, more)
}

/// What all sightings say about an instruction, and the counts for the card.
fn seen(ev: &Evidence, i: &Insn, seen: &Seen, c: &Code) -> (Vec<Word>, Vec<String>) {
    let at_least = if c.at_least { "at least " } else { "" };
    let mut counts = format!("Seen {at_least}{} time{}", commas(c.hits as u64), if c.hits == 1 { "" } else { "s" });
    let ways = c.taken + c.not_taken > 0;
    if ways {
        counts += &format!(", {} taken, {} not", commas(c.taken as u64), commas(c.not_taken as u64));
    }
    let mut more = if c.hits > 0 { vec![counts] } else { vec![] };
    // The row may have no room for even the one.
    if !c.to.is_empty() {
        let all = c.to.iter().map(|t| format!("{} {}", target(ev, seen, t).0, if c.to.len() > 1 { commas(t.hits as u64) } else { String::new() }).trim_end().to_string());
        more.push(format!("Went to {}{}", all.collect::<Vec<_>>().join(", "), if c.more { " and others" } else { "" }));
    }
    let args = c.args.iter().enumerate().filter_map(|(n, k)| Some(format!("arg {}: {}", n + 1, always(*k, c.hits)?)));
    let mut kinds: Vec<String> = c.errors.first().map(|e| failure(*e)).into_iter().collect();
    kinds.extend(always(c.value, c.hits).filter(|_| i.flow == Flow::Call).map(|k| format!("result {k}")));
    kinds.extend(args);
    let words = if ways && i.flow == Flow::Cond {
        vec![Word::new(format!("{at_least}{} taken, {} not", commas(c.taken as u64), commas(c.not_taken as u64)), Tone::Quiet)]
    } else if let Some(k) = kinds.first() {
        vec![Word::new(k, if c.errors.is_empty() { Tone::Quiet } else { Tone::Bad })]
    } else {
        used(ev, i, seen, c)
    };
    if kinds.len() > 1 {
        more.push(kinds.join(", "));
    }
    (words, more)
}

/// What the data was that an instruction worked with, unless the instruction itself says so.
fn used(ev: &Evidence, i: &Insn, seen: &Seen, c: &Code) -> Vec<Word> {
    let Some(u) = c.uses.iter().max_by_key(|u| u.hits) else { return vec![] };
    let mut out = match &u.data {
        Data::Module { build, rva } if u.base != Use::NO_BASE && i.target.is_none() => {
            let (name, va) = target(ev, seen, &To { build: *build, rva: *rva, name: None, hits: 0 });
            let name = Word::new(name, Tone::Name);
            vec![Word::new("→ ", Tone::Quiet), va.map_or(name.clone(), |va| name.to(Link::Address(va.wrapping_add(ev.slide))))]
        }
        Data::Block(size, at) => vec![Word::new(format!("heap, {} bytes, +{at:X} inside", commas(*size as u64)), Tone::Quiet)],
        _ => return vec![],
    };
    let others = c.uses.len() - 1 + c.more_uses as usize;
    if others > 0 {
        out.push(Word::new(format!(" +{others}"), Tone::Quiet));
    }
    out
}

/// What a value was each time. One sighting says nothing about the next.
pub(super) fn always(k: Kinds, hits: u32) -> Option<String> {
    let names = [
        (Kinds::ZERO, "0"),
        (Kinds::TEXT, "text"),
        (Kinds::WIDE, "wide text"),
        (Kinds::HANDLE, "a handle"),
        (Kinds::CODE, "code"),
        (Kinds::STACK, "on the stack"),
        (Kinds::HEAP, "on the heap"),
        (Kinds::DATA, "data of a module"),
    ];
    names.iter().find(|n| hits > 1 && k.has(n.0)).map(|n| format!("always {} so far", n.1))
}

fn failure(code: u32) -> String {
    win32::constants(code as u64, 4).first().map_or_else(|| format!("failed with error {code}"), |c| format!("failed with {}", c.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_is_not_always() {
        assert_eq!(always(Kinds::of(Kinds::TEXT), 1), None);
        assert_eq!(always(Kinds::of(Kinds::TEXT), 12).as_deref(), Some("always text so far"));
        assert_eq!(always(Kinds::UNKNOWN, 12), None);
        assert_eq!(always(Kinds::of(0), 12), None, "seen, and nothing in common");
    }

    #[test]
    fn names_take_the_place_of_the_number() {
        let read = |tokens: &[(Tok, &str)]| {
            let mut t = tokens.iter().map(|(t, s)| (*t, s.to_string())).collect();
            put_name(&mut t, "Player.health".into(), Tok::Name);
            t.into_iter().map(|t| t.1).collect::<String>()
        };
        let (m, r, n) = (Tok::Text, Tok::Register, Tok::Number);
        assert_eq!(read(&[(m, "["), (r, "rbx"), (m, "+"), (n, "0x18"), (m, "]")]), "[rbx+Player.health]");
        assert_eq!(read(&[(m, "dword ptr ["), (r, "rbx"), (m, "],"), (r, "eax")]), "dword ptr [rbx+Player.health],eax");
        assert_eq!(read(&[(m, "["), (r, "rbx"), (m, "+"), (r, "rcx"), (m, "*4]")]), "[rbx+rcx*4]");
    }

    #[test]
    fn stops_are_quick_only_right_after_another() {
        let mut c = Calm::default();
        let here = Some(Pos2::ZERO);
        c.stopped(Some((When::Now, 1)), 10.0, here);
        assert!(!c.quick && c.pointer == here);
        c.stopped(Some((When::Now, 2)), 10.1, None);
        assert!(c.quick);
        // A stop that lasts changes nothing.
        c.stopped(Some((When::Now, 2)), 20.0, here);
        assert!(c.quick && c.pointer.is_none());
        c.stopped(Some((When::Now, 3)), 20.0, None);
        assert!(!c.quick);
    }
}
