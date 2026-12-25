//! Where a value came from, and what an input reached.
//!
//! A recording answers exactly: every step is known with what it was given, so the way back is read off
//! it. Without one there is the last write that was watched, and then the code before the instruction,
//! which says how a value is made but not which of its ways was taken.
use super::{
    eval::{self, Values},
    evidence::Evidence,
    phrase::{Link, Tone, Word},
};
use crate::{
    core::ask::Ask,
    dbg::{Memory, What, moment::When, recording::{FLAGS, Recording, Written}},
};
use iced_x86::{ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register, RflagsBits};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

/// The longest way back that is told.
const LONG: usize = 12;
/// How many pointers a lasting path leads through at most.
const DEEP: usize = 8;
/// So near to what a call has changed something may have been written by it too.
const CLOSE: u64 = 16;
/// The flags that calculations leave, as iced numbers them.
const STATUS: u32 = RflagsBits::OF | RflagsBits::SF | RflagsBits::ZF | RflagsBits::AF | RflagsBits::CF | RflagsBits::PF;
/// Code before an instruction that is looked at without a recording, and memory behind a pointer.
const NEAR: u64 = 0x1_0000;

/// What is being asked about.
#[derive(Clone, PartialEq, Debug)]
pub enum Want {
    /// By the number iced and the unwinder use, `rax` being 0.
    Register(u8),
    Memory(Range<u64>),
}

/// One stop on the way a value took, newest first.
#[derive(Clone, PartialEq, Debug)]
pub struct Came {
    pub at: u64,
    /// In the recording, if it is in there.
    pub step: Option<u32>,
    pub text: Vec<Word>,
    pub kind: How,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    Copied,
    Computed,
    Written,
    Result,
    Global,
    Constant,
    /// From before the recording, or from the system.
    Outside,
    Unknown,
}

/// Some bytes that hold a value.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Piece {
    place: Place,
    size: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// The widest general register, `XMM` for all that share its number, or `ST`, and from which byte on.
    Register(Register, usize),
    Memory(u64),
}

impl Piece {
    fn memory(at: u64, size: usize) -> Self {
        Self { place: Place::Memory(at), size }
    }

    fn register(r: Register) -> Option<Self> {
        let whole = if r.is_gpr() {
            r.full_register()
        } else if r.is_vector_register() {
            Register::XMM0 + r.number() as u32
        } else if r.is_st() {
            r
        } else {
            return None;
        };
        let high = matches!(r, Register::AH | Register::BH | Register::CH | Register::DH) as usize;
        Some(Self { place: Place::Register(whole, high), size: r.size() })
    }

    /// `size` bytes from `by` on, as far as there are any.
    fn part(self, by: usize, size: usize) -> Option<Self> {
        let size = size.min(self.size.checked_sub(by).filter(|n| *n > 0)?);
        let place = match self.place {
            Place::Register(r, from) => Place::Register(r, from + by),
            Place::Memory(at) => Place::Memory(at + by as u64),
        };
        Some(Self { place, size })
    }
}

/// What an instruction made of what it had.
enum Source {
    /// These bytes, unchanged.
    Copy(Piece),
    /// The same, but they were elsewhere in what it calculated with.
    Moved(Piece),
    /// Worked out from these.
    Made(Vec<Piece>),
    Constant(String),
    /// It left them alone.
    Kept,
}

/// The program before a step, for whoever reads instructions. Memory only as far as the step used it.
struct At<'a> {
    made: &'a Recording,
    step: usize,
}

impl Values for At<'_> {
    fn register(&self, r: Register) -> Option<u64> {
        let v = self.made.registers(self.step)[r.is_gpr().then(|| r.full_register().number())?];
        Some(cut(v, r))
    }
    fn flags(&self) -> Option<u32> {
        Some(self.made.registers(self.step)[FLAGS] as u32)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let Some((_, v, size)) = self.made.reads(self.step).iter().find(|r| r.0 == va) else { return 0 };
        let n = out.len().min(*size as usize);
        out[..n].copy_from_slice(&v.to_le_bytes()[..n]);
        n
    }
}

/// The part of a whole register that has a name of its own.
fn cut(v: u64, r: Register) -> u64 {
    let v = if matches!(r, Register::AH | Register::BH | Register::CH | Register::DH) { v >> 8 } else { v };
    if r.size() < 8 { v & ((1 << (r.size() * 8)) - 1) } else { v }
}

/// The way back from a value, at most 12 stops, and whether it is exact. Asks the recording first,
/// then `Journal::writer`, then the code itself.
pub fn origin(ev: &Evidence, want: &Want) -> (Vec<Came>, bool) {
    let size = ev.bits() as usize / 8;
    let piece = match want {
        Want::Register(n) => Piece { place: Place::Register(Register::RAX + *n as u32, 0), size },
        Want::Memory(r) if r.is_empty() => return (vec![], false),
        Want::Memory(r) => Piece::memory(r.start, (r.end - r.start) as usize),
    };
    let mut way = Way { ev, out: vec![], exact: true, mixed: false };
    if let Some((made, step)) = ev.recording.and_then(|r| Some((r, standing(ev, r)?))) {
        way.recorded(made, piece, step);
    } else {
        way.exact = false;
        let writer = if let Place::Memory(at) = piece.place { way.watched(at, piece.size, None) } else { false };
        if !writer {
            way.in_code(piece);
        }
    }
    way.out.truncate(LONG);
    (way.out, way.exact)
}

/// The step before which the program is shown, or the one after the last.
fn standing(ev: &Evidence, made: &Recording) -> Option<usize> {
    let m = ev.moment.filter(|m| m.frame == 0)?;
    let end = || (made.stop() != 0 && m.view.stop == made.stop() && m.view.thread == made.thread()).then_some(made.len());
    match m.when {
        When::Step(n) => Some(n as usize).filter(|n| *n <= made.len()),
        When::Now | When::Stop(_) => end(),
    }
}

/// The same way as an expression that finds the value again in the next run.
pub fn path(chain: &[Came]) -> Option<String> {
    // The end of the way says it, so that the user sees what will be kept.
    let last = chain.last().filter(|c| c.kind == How::Global)?;
    last.text.iter().find(|w| w.tone == Tone::Name && w.text.contains('[')).map(|w| w.text.clone())
}

struct Way<'a> {
    ev: &'a Evidence<'a>,
    out: Vec<Came>,
    exact: bool,
    /// Something was worked out on the way, so it is not known which bytes of what it was made of matter.
    mixed: bool,
}

fn quiet(text: impl Into<String>) -> Word {
    Word::new(text, Tone::Quiet)
}
fn name(text: impl Into<String>) -> Word {
    Word::new(text, Tone::Name)
}

impl Way<'_> {
    fn add(&mut self, at: u64, step: Option<usize>, kind: How, text: Vec<Word>) {
        self.out.push(Came { at, step: step.map(|s| s as u32), text, kind });
    }

    /// `demo.exe+12`, as a link to the moment.
    fn place(&self, made: &Recording, step: usize) -> Word {
        use super::eval::Naming;
        let ip = made.ip(step);
        let spot = made.spot(ip);
        name(self.ev.name(ip).unwrap_or_else(|| spot.text(made.modules()))).to(Link::Spot(spot, Some(step as u32)))
    }

    /// An operand as the listing writes it.
    fn text(&self, made: &Recording, step: usize, i: &Instruction, k: u32) -> String {
        let code = made.code(step).unwrap_or_default();
        let read = eval::read(code, i.ip(), made.arch().ptr_size() as u32 * 8, &At { made, step }, self.ev);
        read.and_then(|r| r.operands.get(k as usize).map(|o| o.text.clone())).unwrap_or_else(|| "memory".into())
    }

    // ---- in a recording

    fn recorded(&mut self, made: &Recording, mut p: Piece, mut step: usize) {
        while self.out.len() < LONG {
            let next = match p.place {
                Place::Memory(at) => self.memory_before(made, at, p.size, step),
                Place::Register(..) => self.register_before(made, p, step),
            };
            let Some(next) = next else { return };
            (p, step) = next;
        }
        // It goes on, but nobody reads that far.
    }

    /// The step before `step` that wrote to memory, and what it wrote.
    fn memory_before(&mut self, made: &Recording, at: u64, size: usize, step: usize) -> Option<(Piece, usize)> {
        let end = at + size as u64;
        let there = self.found(made, at, size, step);
        let writes = made.writes(0..step);
        let w = writes.iter().rposition(|w| w.at < end && w.range().end > at);
        let since = w.map(|i| writes[i].step as usize);
        // Whether these bytes are what is there now, as far as they are the same ones.
        let as_now = |from: u64, b: &[u8]| there.as_ref().is_none_or(|now| (from..).zip(b).all(|(va, b)| va.checked_sub(at).and_then(|i| now.get(i as usize)).is_none_or(|n| n == b)));
        // From when on it was found like that, and the last time that it was not.
        let (mut first, mut other) = (step, since.filter(|_| w.is_some_and(|i| !as_now(writes[i].at, &writes[i].new))));
        for (n, (from, v, size)) in made.reads_back(since.map_or(0, |n| n + 1)..step) {
            if !as_now(from, &v.to_le_bytes()[..size as usize]) {
                other = Some(n);
                break;
            }
            if from <= at && from + size as u64 >= end {
                first = n;
            }
        }
        let unwatched = made.unwatched(&(at..end), other.or(since).unwrap_or(0)..first);
        if let Some(n) = other {
            self.changed_outside(made, at, step, n, unwatched);
            return None;
        }
        let row = self.out.len();
        let again = made.blinds(since.map_or(0, |n| n + 1)..first).rfind(|b| rewrote(made, b.0, at));
        let next = if let Some(i) = w {
            self.exact &= unwatched.is_none();
            self.written(made, writes, i, at.max(writes[i].at)..end.min(writes[i].range().end), at..end)
        } else if let Some((k, who)) = unwatched {
            // The first time anybody looked, something had run already.
            self.exact = false;
            self.add(made.ip(k), Some(k), How::Unknown, vec![quiet("there already when first read, perhaps from "), name(who).to(self.place(made, k).link.unwrap())]);
            return None;
        } else {
            self.from_before(made, at, size, step, there);
            None
        };
        // Only what changes can be seen of a call that ran over.
        if let Some((k, who)) = again
            && let Some(c) = self.out.get_mut(row)
        {
            c.text.extend([quiet(", or by "), name(who).to(Link::Spot(made.spot(made.ip(k)), Some(k as u32))), quiet(", which left it as it was")]);
            self.exact = false;
        }
        next
    }

    /// What memory held before a step, if the step says so, or else the moment that is shown.
    fn found(&self, made: &Recording, at: u64, size: usize, step: usize) -> Option<Vec<u8>> {
        let mut b = vec![0; size];
        let read = step < made.len() && {
            let mut left = size;
            for (from, v, n) in made.reads(step) {
                for (va, byte) in (*from..).zip(&v.to_le_bytes()[..*n as usize]) {
                    if let Some(b) = va.checked_sub(at).and_then(|i| b.get_mut(i as usize)) {
                        *b = *byte;
                        left = left.saturating_sub(1);
                    }
                }
            }
            left == 0
        };
        let shown = || self.ev.moment.is_some_and(|m| self.out.is_empty() && m.sure(at..at + size as u64));
        if read || shown() && Memory::read(self.ev.moment?, at, &mut b) == size { Some(b) } else { None }
    }

    /// `after`: the last step that wrote or found something else there.
    fn changed_outside(&mut self, made: &Recording, at: u64, step: usize, after: usize, by: Option<(usize, &str)>) {
        let mut text = vec![quiet("changed outside the recording's sight after "), self.place(made, after)];
        if let Some((k, who)) = by {
            text.extend([quiet(", perhaps by "), name(who).to(self.place(made, k).link.unwrap())]);
        }
        self.add(at, Some(step.min(made.len() - 1)), How::Outside, text);
    }

    /// The write that made these bytes, and what it took them from. `asked` is all that is asked about.
    fn written(&mut self, made: &Recording, writes: &[Written], n: usize, bytes: Range<u64>, asked: Range<u64>) -> Option<(Piece, usize)> {
        let w = &writes[n];
        let (at, size, wanted) = (bytes.start, (bytes.end - bytes.start) as usize, (asked.end - asked.start) as usize);
        let step = w.step as usize;
        let ip = made.ip(step);
        if let Some(who) = made.blind(step) {
            let who_at = name(who).to(self.place(made, step).link.unwrap());
            // Only those that changed were found. It has written the others too, for all that is known.
            if let Some((from, size)) = copied(made, step, who, asked) {
                let part = self.part(size, wanted);
                self.add(ip, Some(step), How::Copied, [vec![quiet("copied by "), who_at], part].concat());
                return Some((Piece::memory(from, size), step));
            }
            // More than a number of the usual size may be the work of several.
            self.exact &= !(self.mixed && size < wanted && wanted > 4);
            self.add(ip, Some(step), How::Result, vec![quiet("written while "), who_at, quiet(" ran")]);
            return None;
        }
        let written = [quiet("written at "), self.place(made, step)];
        let Some(i) = made.instruction(step) else {
            self.exact = false;
            self.add(ip, Some(step), How::Written, written.into());
            return None;
        };
        let by = (at - w.at) as usize;
        let (mut p, mut step, mut size) = (stored(&i, made, step, by, size), step, size);
        // A copy in rounds is one copy.
        if let Source::Copy(Piece { place: Place::Memory(from), .. }) = p
            && i.is_string_instruction()
            && size < wanted
        {
            let (range, first) = rounds(made, writes, n);
            let (whole, last) = (self.wanted(at, wanted, w, &range), step);
            if whole.end - whole.start > size as u64 {
                size = (whole.end - whole.start) as usize;
                p = Source::Copy(Piece::memory(from.wrapping_sub(at).wrapping_add(whole.start), size));
                step = first;
                let part = self.part(size, wanted);
                self.add(ip, Some(last), How::Written, [written.to_vec(), part].concat());
                return self.follow(made, step, &i, p);
            }
        }
        let mut text = written.to_vec();
        text.extend(self.taken(made, step, &i, &p));
        text.extend(self.part(size, wanted));
        self.add(ip, Some(step), How::Written, text);
        self.follow(made, step, &i, p)
    }

    /// What is said when only some of the bytes were made there.
    fn part(&mut self, size: usize, wanted: usize) -> Vec<Word> {
        if size >= wanted {
            return vec![];
        }
        // They need not be those that matter.
        self.exact &= !self.mixed;
        vec![quiet(" in part")]
    }

    /// What of the bytes asked about lies in the rounds of one copy.
    fn wanted(&self, at: u64, wanted: usize, w: &Written, rounds: &Range<u64>) -> Range<u64> {
        // The last write lies at either end of them, depending on the direction.
        let end = at + w.new.len() as u64;
        if rounds.start == w.at { at..rounds.end.min(at + wanted as u64) } else { rounds.start.max(end.saturating_sub(wanted as u64))..end }
    }

    /// ` from ecx` behind the place of a write.
    fn taken(&self, made: &Recording, step: usize, i: &Instruction, s: &Source) -> Vec<Word> {
        match s {
            Source::Copy(Piece { place: Place::Register(..), .. }) if i.op_count() > 0 => {
                let k = (0..i.op_count()).rev().find(|k| i.op_kind(*k) == OpKind::Register);
                k.map_or(vec![], |k| vec![quiet(" from "), name(self.text(made, step, i, k))])
            }
            _ => vec![],
        }
    }

    /// The step before `step` that gave a register its value.
    fn register_before(&mut self, made: &Recording, mut p: Piece, step: usize) -> Option<(Piece, usize)> {
        for n in (0..step).rev() {
            let Place::Register(r, from) = p.place else { return None };
            let Some(i) = made.instruction(n) else {
                // Without its code only a change can be seen.
                let same = made.state(n + 1).zip(r.is_gpr().then(|| r.number())).is_some_and(|(s, k)| s[k] == made.registers(n)[k]);
                if same {
                    continue;
                }
                self.exact = false;
                self.add(made.ip(n), Some(n), How::Unknown, vec![quiet("set at "), self.place(made, n)]);
                return None;
            };
            if let Some(who) = made.blind(n) {
                if !left(made, n, r) {
                    continue;
                }
                let who = name(who).to(self.place(made, n).link.unwrap());
                let result = matches!(r, Register::RAX | Register::XMM0 | Register::ST0);
                let (kind, text) = if result { (How::Result, "result of ") } else { (How::Outside, "left there by ") };
                self.add(made.ip(n), Some(n), kind, vec![quiet(text), who]);
                return None;
            }
            // Loading and storing moves all of the stack of the x87.
            if let Place::Register(st, 0) = p.place && st.is_st() {
                let was = st.number() as i32 + i.fpu_stack_increment_info().increment();
                if was >= 0 {
                    p.place = Place::Register(Register::ST0 + was as u32 % 8, 0);
                }
                if was < 0 || moves_st(&i, was as u32) {
                    return self.loaded(made, n, &i, floated(&i, made, n, was), p.size);
                }
                continue;
            }
            match given(&i, made, n, &p) {
                Source::Kept => {}
                s => {
                    let (at, size) = match &s {
                        Source::Copy(Piece { place: Place::Memory(at), size }) => (*at, *size),
                        _ => return self.loaded(made, n, &i, s, p.size),
                    };
                    let next = self.loaded(made, n, &i, s, p.size);
                    // It is looked at before the instruction does so, and may have changed in between.
                    let took = made.state(n + 1).filter(|_| r.is_gpr()).map(|s| s[r.number()] >> (8 * from));
                    let there = self.found(made, at, size, n);
                    if took.zip(there).is_some_and(|(took, there)| took.to_le_bytes()[..size] != there[..]) {
                        self.changed_outside(made, at, n, n, None);
                        return None;
                    }
                    return next;
                }
            }
        }
        let text = Word::new(format!("{} already when the recording began", register_name(&p, made)), Tone::Quiet);
        self.add(made.ip(0), Some(0), How::Outside, vec![text]);
        None
    }

    /// Say how a register got its value.
    fn loaded(&mut self, made: &Recording, step: usize, i: &Instruction, s: Source, wanted: usize) -> Option<(Piece, usize)> {
        let ip = made.ip(step);
        let link = Link::Spot(made.spot(ip), Some(step as u32));
        let part = if partial(i) { self.part(i.op0_register().size(), wanted.min(8)) } else { vec![] };
        match &s {
            Source::Copy(p) => {
                let text = match p.place {
                    _ if matches!(i.mnemonic(), Mnemonic::Pop | Mnemonic::Leave) => vec![quiet("popped from the stack").to(link)],
                    Place::Memory(_) => {
                        let k = (0..i.op_count()).rev().find(|k| i.op_kind(*k) != OpKind::Register).unwrap_or(0);
                        vec![name(self.text(made, step, i, k)).to(link)]
                    }
                    Place::Register(r, _) => {
                        let k = (0..i.op_count()).find(|k| i.op_kind(*k) == OpKind::Register && Piece::register(i.op_register(*k)).is_some_and(|o| matches!(o.place, Place::Register(o, _) if o == r)));
                        vec![name(k.map_or_else(|| register_name(p, made), |k| self.text(made, step, i, k))).to(link)]
                    }
                };
                self.add(ip, Some(step), How::Copied, [text, part].concat());
            }
            Source::Made(_) | Source::Moved(_) => self.add(ip, Some(step), How::Computed, vec![quiet("computed by "), name(self.instruction(made, step, i)).to(link)]),
            Source::Constant(text) => {
                self.add(ip, Some(step), How::Constant, vec![quiet("always "), Word::new(text.clone(), Tone::Number).to(link)]);
            }
            Source::Kept => {}
        }
        self.follow(made, step, i, s)
    }

    fn instruction(&self, made: &Recording, step: usize, i: &Instruction) -> String {
        let all: Vec<String> = (0..i.op_count()).map(|k| self.text(made, step, i, k)).collect();
        format!("{} {}", format!("{:?}", i.mnemonic()).to_lowercase(), all.join(", ")).trim_end().to_string()
    }

    /// The step before `step` that set these flags, and the one thing it looked at.
    fn flags_before(&mut self, made: &Recording, step: usize, flags: u32) -> Option<(Piece, usize)> {
        for n in (0..step).rev() {
            let Some(i) = made.instruction(n) else {
                self.exact = false;
                return None;
            };
            if let Some(who) = made.blind(n) {
                let who = name(who).to(self.place(made, n).link.unwrap());
                self.add(made.ip(n), Some(n), How::Outside, vec![quiet("decided by "), who]);
                return None;
            }
            if i.rflags_modified() & flags != 0 {
                let text = name(self.instruction(made, n, &i)).to(Link::Spot(made.spot(made.ip(n)), Some(n as u32)));
                self.add(made.ip(n), Some(n), How::Computed, vec![quiet("decided by "), text]);
                let from = if fixed(&i).is_some() { vec![] } else { inputs(&i, made, n) };
                return self.follow(made, n, &i, Source::Made(from));
            }
        }
        self.add(made.ip(0), Some(0), How::Outside, vec![quiet("decided before the recording began")]);
        None
    }

    /// Where the way goes on: to the one thing that a value was made of. Of several none is the origin.
    fn follow(&mut self, made: &Recording, step: usize, i: &Instruction, s: Source) -> Option<(Piece, usize)> {
        match s {
            Source::Copy(p) | Source::Moved(p) => Some((p, step)),
            Source::Made(from) => {
                let one: Vec<Piece> = from.into_iter().filter(|p| !matches!(p.place, Place::Memory(at) if self.never_written(at))).collect();
                let flags = i.rflags_read() & STATUS;
                match one[..] {
                    [p] if flags == 0 => {
                        self.mixed = true;
                        Some((p, step))
                    }
                    [] if flags != 0 => self.flags_before(made, step, flags),
                    _ => None,
                }
            }
            Source::Constant(_) if matches!(self.out.last(), Some(Came { kind: How::Written, .. })) => {
                let text = if matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) {
                    vec![quiet("where the call returns to")]
                } else {
                    let Source::Constant(text) = s else { unreachable!() };
                    vec![quiet("always "), Word::new(text, Tone::Number)]
                };
                self.add(made.ip(step), Some(step), How::Constant, text);
                None
            }
            _ => None,
        }
    }

    /// Whether memory is that of a file and cannot be written.
    fn never_written(&self, at: u64) -> bool {
        let region = self.ev.moment.and_then(|m| m.region_at(at));
        region.is_some_and(|r| !r.write && r.kind == crate::dbg::RegionKind::Image)
    }

    /// Memory that nobody has written in the recording.
    fn from_before(&mut self, made: &Recording, at: u64, size: usize, step: usize, there: Option<Vec<u8>>) {
        let shown = Some(step.min(made.len().saturating_sub(1)));
        if self.never_written(at) {
            let spot = made.spot(at);
            return self.add(at, shown, How::Constant, vec![quiet("a constant at "), name(spot.text(made.modules())).to(Link::Spot(spot, None))]);
        }
        if self.watched(at, size, there.as_deref()) {
            // Between two writes that were watched there can have been others.
            self.exact = false;
            return;
        }
        match lasting(made, step, at, DEEP) {
            Some(path) => {
                let width = match size {
                    1 => "byte ",
                    2 => "word ",
                    4 if made.arch().ptr_size() == 8 => "dword ",
                    8 if made.arch().ptr_size() == 4 => "qword ",
                    _ => "",
                };
                self.add(at, shown, How::Global, vec![quiet("there already, found again at "), name(format!("{width}[{path}]")).to(Link::Address(at))]);
            }
            None => self.add(at, shown, How::Outside, vec![quiet("there already when the recording began")]),
        }
    }

    /// The last write that a breakpoint or a step has seen, if what it wrote is still there.
    fn watched(&mut self, at: u64, size: usize, there: Option<&[u8]>) -> bool {
        let Some(e) = self.ev.journal.writer(at..at + size as u64) else { return false };
        let What::Access { new, address, size: wide, .. } = e.what else { return false };
        let mut now = vec![0; size];
        let now = match (there, self.ev.moment) {
            (Some(b), _) => Some(b),
            (None, Some(m)) => (Memory::read(m, at, &mut now) == size).then_some(&now[..]),
            _ => None,
        };
        let from = (at - address) as usize;
        let same = |now: &[u8]| from + size > 8 || wide > 8 || new.to_le_bytes()[from..from + size] == *now;
        if !now.is_none_or(same) {
            return false;
        }
        let text = vec![Word::new(self.ev.journal.line(e), Tone::Plain).to(Link::Spot(e.at, None))];
        self.add(e.at.address(&self.ev.journal.modules), None, How::Written, text);
        true
    }

    // ---- in the code alone

    /// Walk the function backwards from where the program stands.
    fn in_code(&mut self, p: Piece) {
        let Some(m) = self.ev.moment else { return };
        let ip = if m.frame == 0 { m.view.ip() } else { m.view.frames.get(m.frame).map(|f| f.ip) };
        let Some((ip, code)) = ip.and_then(|ip| Some((ip, self.function(ip)?))) else { return };
        let Some(mut at) = code.iter().position(|i| i.ip() == ip) else { return };
        let Place::Register(r, _) = p.place else { return };
        let (mut r, mut size) = (r, p.size);
        while self.out.len() < LONG {
            let found = setters(&code, at, r);
            let [n] = found[..] else {
                if found.len() > 1 {
                    let mut text = vec![quiet("set at ")];
                    for (k, n) in found.iter().take(4).enumerate() {
                        text.extend((k > 0).then(|| quiet(" or ")));
                        text.push(self.near(code[*n].ip()));
                    }
                    self.add(code[found[0]].ip(), None, How::Unknown, text);
                } else {
                    let first = code.first().map_or(ip, |i| i.ip());
                    self.add(first, None, How::Outside, vec![quiet(format!("{} as the function got it", format!("{:?}", narrow(r, self.ev.bits())).to_lowercase()))]);
                }
                return;
            };
            let i = &code[n];
            let here = self.near(i.ip());
            if matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) {
                use super::eval::Naming;
                let target = Some(i.near_branch_target()).filter(|t| *t != 0).or_else(|| i.is_ip_rel_memory_operand().then(|| i.ip_rel_memory_address()));
                let who = target.and_then(|t| self.ev.name(t)).unwrap_or_else(|| "a call".into());
                let result = r == Register::RAX;
                self.add(i.ip(), None, if result { How::Result } else { How::Unknown }, vec![quiet(if result { "result of " } else { "left there by " }), Word { text: who, ..here }]);
                return;
            }
            let operand = |k: u32| {
                let b = self.ev.bits();
                let text = eval::read(&self.bytes_of(i), i.ip(), b, m, self.ev).and_then(|r| r.operands.into_iter().nth(k as usize)).map(|o| o.text);
                text.unwrap_or_else(|| "memory".into())
            };
            let source = |k: u32| (i.op_count() > k && i.op_kind(k) == OpKind::Register).then(|| Piece::register(i.op_register(k))).flatten();
            let (kind, text, next) = match i.mnemonic() {
                _ if let Some(text) = fixed(i) => (How::Constant, vec![quiet("always "), Word { text, tone: Tone::Number, ..here }], None),
                m if copies(m) && i.op_count() == 2 => match (i.op_kind(1), source(1)) {
                    (OpKind::Register, s) => (How::Copied, vec![Word { text: operand(1), ..here }], s),
                    (OpKind::Memory, _) => {
                        let fixed = i.is_ip_rel_memory_operand() || i.memory_base() == Register::None && i.memory_index() == Register::None;
                        (if fixed { How::Global } else { How::Copied }, vec![Word { text: operand(1), ..here }], None)
                    }
                    _ => (How::Constant, vec![quiet("always "), Word { text: operand(1), tone: Tone::Number, ..here }], None),
                },
                Mnemonic::Pop => (How::Copied, vec![Word { text: "popped from the stack".into(), ..here }], None),
                _ => {
                    let all: Vec<String> = (0..i.op_count()).map(operand).collect();
                    let text = format!("{} {}", format!("{:?}", i.mnemonic()).to_lowercase(), all.join(", "));
                    (How::Computed, vec![quiet("computed by "), Word { text, ..here }], None)
                }
            };
            self.add(i.ip(), None, kind, text);
            let Some(Piece { place: Place::Register(next, _), size: s }) = next else { return };
            (r, size, at) = (next, size.min(s), n);
        }
    }

    fn near(&self, ip: u64) -> Word {
        use super::eval::Naming;
        name(self.ev.name(ip).unwrap_or_else(|| format!("{ip:X}"))).to(Link::Address(ip))
    }

    fn bytes_of(&self, i: &Instruction) -> Vec<u8> {
        let mut b = vec![0; i.len()];
        self.code_at(i.ip(), &mut b);
        b
    }

    /// Bytes of the document at an address of the program.
    fn code_at(&self, ip: u64, out: &mut [u8]) -> usize {
        self.ev.image.map_or(0, |i| super::evidence::bytes(i, self.ev.snap, ip.wrapping_sub(self.ev.slide), out))
    }

    /// The instructions from the start of the function to this one.
    fn function(&self, ip: u64) -> Option<Vec<Instruction>> {
        let va = ip.wrapping_sub(self.ev.slide);
        let start = self.ev.image?.named_before(va)?.0;
        let mut b = vec![0; (va.checked_sub(start).filter(|d| *d < NEAR)? + 15) as usize];
        let n = self.code_at(start.wrapping_add(self.ev.slide), &mut b);
        let all: Vec<Instruction> = Decoder::with_ip(self.ev.bits(), &b[..n], start.wrapping_add(self.ev.slide), DecoderOptions::NONE).into_iter().take_while(|i| i.ip() <= ip).collect();
        all.last().is_some_and(|i| i.ip() == ip).then_some(all)
    }
}

/// Registers by the name the program has for them.
fn register_name(p: &Piece, made: &Recording) -> String {
    let Place::Register(r, _) = p.place else { return String::new() };
    format!("{:?}", narrow(r, made.arch().ptr_size() as u32 * 8)).to_lowercase()
}

fn narrow(r: Register, bits: u32) -> Register {
    if bits == 32 && r.is_gpr() { r.full_register32() } else { r }
}

/// Instructions whose first operand becomes the second, or the lower part of it.
fn copies(m: Mnemonic) -> bool {
    use Mnemonic::*;
    matches!(
        m,
        Mov | Movzx | Movsx | Movsxd | Movd | Movq | Movss | Movsd | Movaps | Movapd | Movups | Movupd | Movdqa | Movdqu | Movnti | Movntdq | Movntps | Movntpd | Lddqu | Vmovd | Vmovq
            | Vmovaps | Vmovapd | Vmovups | Vmovupd | Vmovdqa | Vmovdqu | Vlddqu | Vmovntdq | Vmovntps | Vmovntpd | Vmovss | Vmovsd
    )
}

/// What an instruction leaves whatever was there before: `xor eax, eax` and its like.
fn fixed(i: &Instruction) -> Option<String> {
    use Mnemonic::*;
    match i.mnemonic() {
        Xor | Sub | Pxor | Xorps | Xorpd | Psubb | Psubw | Psubd | Psubq if same(i, 0) => Some("0".into()),
        Vpxor | Vxorps | Vxorpd if same(i, 1) => Some("0".into()),
        Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq if same(i, 0) => Some("all ones".into()),
        Vpcmpeqb | Vpcmpeqw | Vpcmpeqd | Vpcmpeqq if same(i, 1) => Some("all ones".into()),
        // Shorter to write than `mov`.
        And if number(i, 1)?.0 == 0 => immediate(i, 1),
        Or if number(i, 1).is_some_and(|(v, all)| v == all) => immediate(i, 1),
        _ => None,
    }
}

/// Whether the last two operands, of which this is the first, are the same register.
fn same(i: &Instruction, k: u32) -> bool {
    i.op_count() == k + 2 && i.op_kind(k) == OpKind::Register && i.op_kind(k + 1) == OpKind::Register && i.op_register(k) == i.op_register(k + 1)
}

/// `sbb eax, eax`: all of its bits are the carry, whatever was in the register.
fn carry(i: &Instruction) -> bool {
    i.mnemonic() == Mnemonic::Sbb && same(i, 0)
}

/// Whether it leaves the rest of its register as it was.
fn partial(i: &Instruction) -> bool {
    i.op_count() > 0 && i.op_kind(0) == OpKind::Register && i.op_register(0).is_gpr() && i.op_register(0).size() < 4
}

/// Operand `k` of a step.
fn operand(i: &Instruction, k: u32, made: &Recording, step: usize) -> Option<Piece> {
    match i.op_kind(k) {
        OpKind::Register => Piece::register(i.op_register(k)),
        _ if i.try_immediate(k).is_ok() => None,
        _ => {
            let read = made.reads(step).first().map(|r| r.0).or_else(|| made.writes(step..step + 1).first().map(|w| w.at))?;
            Some(Piece::memory(read, i.memory_size().size()))
        }
    }
}

/// A constant operand as wide as what it goes to, and the largest that fits in there.
fn number(i: &Instruction, k: u32) -> Option<(u64, u64)> {
    let size = match i.op0_kind() {
        OpKind::Register => i.op0_register().size(),
        OpKind::Memory => i.memory_size().size(),
        // Pushed.
        _ => i.stack_pointer_increment().unsigned_abs() as usize,
    };
    let all = u64::MAX >> (64 - 8 * size.clamp(1, 8));
    i.try_immediate(k).ok().map(|v| (v & all, all))
}

fn immediate(i: &Instruction, k: u32) -> Option<String> {
    number(i, k).map(|(v, _)| if v < 10 { v.to_string() } else { format!("0x{v:X}") })
}

/// Where bytes of what a shift by whole bytes leaves in a register were before it.
fn moved(i: &Instruction, from: usize, size: usize) -> Option<Source> {
    use Mnemonic::*;
    if !matches!(i.mnemonic(), Shl | Sal | Shr | Sar | Rol | Ror) || i.op0_kind() != OpKind::Register {
        return None;
    }
    let (r, width) = (Piece::register(i.op0_register())?, i.op0_register().size());
    let bits = i.try_immediate(1).ok()? as usize & if width == 8 { 63 } else { 31 };
    let by = Some(bits / 8).filter(|by| bits % 8 == 0 && *by < width)?;
    let zero = || Some(Source::Constant("0".into()));
    // Those above were cleared.
    let Some(size) = width.checked_sub(from).filter(|n| *n > 0).map(|n| n.min(size)) else { return zero() };
    let (start, size) = match i.mnemonic() {
        Shr if from + by >= width => return zero(),
        Shr | Sar => (from + by, size),
        Shl | Sal if from + size <= by => return zero(),
        Shl | Sal => (from.saturating_sub(by), from + size - from.max(by)),
        Rol => ((from + width - by) % width, size),
        _ => ((from + by) % width, size),
    };
    let around = matches!(i.mnemonic(), Rol | Ror) && start + size > width;
    r.part(start, size).filter(|_| !around).map(Source::Moved)
}

/// Everything that goes into the result of an instruction, except addresses and constants.
fn inputs(i: &Instruction, made: &Recording, step: usize) -> Vec<Piece> {
    let mut info = InstructionInfoFactory::new();
    let info = info.info(i);
    let reads = |a: OpAccess| matches!(a, OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite);
    let explicit = |r: Register| (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::Register && i.op_register(k).full_register() == r.full_register() && reads(info.op_access(k)));
    // Converting and taking a root leave what was above them, which has nothing to do with it.
    let alone = format!("{:?}", i.mnemonic());
    let alone = ["Cvt", "Sqrt", "Rcp", "Rsqrt"].iter().any(|p| alone.starts_with(p)) && i.op_count() == 2;
    let mut all: Vec<Piece> = vec![];
    if alone {
        all.extend(operand(i, 1, made, step));
        return all;
    }
    if carry(i) {
        return all;
    }
    for r in info.used_registers().iter().filter(|r| reads(r.access())).map(|r| r.register()) {
        let address = r.is_gpr() && [i.memory_base(), i.memory_index(), Register::RSP].iter().any(|a| *a != Register::None && a.full_register() == r.full_register());
        if address && !explicit(r) && i.mnemonic() != Mnemonic::Lea {
            continue;
        }
        if let Some(p) = Piece::register(r).filter(|p| !all.iter().any(|a| matches!((a.place, p.place), (Place::Register(a, _), Place::Register(b, _)) if a == b))) {
            all.push(p);
        }
    }
    if let Some(r) = made.reads(step).first() {
        all.push(Piece::memory(r.0, i.memory_size().size().max(r.2 as usize)));
    }
    all
}

/// What an instruction put into a general or vector register.
fn given(i: &Instruction, made: &Recording, step: usize, p: &Piece) -> Source {
    let Place::Register(r, from) = p.place else { return Source::Kept };
    let mut info = InstructionInfoFactory::new();
    let info = info.info(i);
    let writes = |a: OpAccess| matches!(a, OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite);
    let mine = |x: Register| Piece::register(x).filter(|x| matches!(x.place, Place::Register(x, _) if x == r));
    // Writing 32 bits clears the rest, so all of it was written.
    let wrote = info.used_registers().iter().filter(|u| writes(u.access())).filter_map(|u| mine(u.register())).find(|w| {
        let Place::Register(_, at) = w.place else { return false };
        let end = if r.is_gpr() && w.size >= 4 { 8 } else { at + w.size };
        at < from + p.size && end > from
    });
    let Some(wrote) = wrote else { return Source::Kept };
    let Place::Register(_, at) = wrote.place else { return Source::Kept };
    // Where in the source the bytes asked about lie, and how many the write has made.
    let by = from.saturating_sub(at);
    let copy = |s: Option<Piece>| s.and_then(|s| s.part(by, p.size.min(wrote.size.saturating_sub(by)))).map_or(Source::Constant("0".into()), Source::Copy);
    let is_op = |k: u32| i.op_count() > k && i.op_kind(k) == OpKind::Register && mine(i.op_register(k)).is_some();
    let memory = || made.reads(step).first().map(|r| Piece::memory(r.0, r.2 as usize));
    if let Some(v) = fixed(i) {
        return Source::Constant(v);
    }
    if let Some(s) = moved(i, by, p.size).filter(|_| is_op(0)) {
        return s;
    }
    match i.mnemonic() {
        _ if i.is_string_instruction() => if matches!(i.mnemonic(), Mnemonic::Lodsb | Mnemonic::Lodsw | Mnemonic::Lodsd | Mnemonic::Lodsq) && r == Register::RAX { copy(memory()) } else { Source::Made(vec![]) },
        m if copies(m) && i.op_count() == 2 && is_op(0) => match immediate(i, 1) {
            Some(v) => Source::Constant(v),
            None => match operand(i, 1, made, step) {
                // Above what was read there is only its sign.
                Some(s) if matches!(m, Mnemonic::Movsx | Mnemonic::Movsxd) && by >= s.size => Source::Made(vec![s]),
                s => copy(s),
            },
        },
        // Of pushing and popping nothing is worth telling but that it moved.
        _ if r == Register::RSP => Source::Made(vec![]),
        Mnemonic::Pop | Mnemonic::Leave => copy(memory()),
        Mnemonic::Xchg => copy(operand(i, if is_op(0) { 1 } else { 0 }, made, step)),
        Mnemonic::Xadd if is_op(1) && !is_op(0) => copy(operand(i, 0, made, step)),
        Mnemonic::Lea if i.is_ip_rel_memory_operand() || i.memory_base() == Register::None && i.memory_index() == Register::None => {
            Source::Constant(made.spot(i.memory_displacement64()).text(made.modules()))
        }
        _ if i.condition_code() != ConditionCode::None && i.op_count() == 2 => {
            if eval::holds(i.condition_code(), made.registers(step)[FLAGS] as u32) { copy(operand(i, 1, made, step)) } else { Source::Kept }
        }
        _ => Source::Made(inputs(i, made, step)),
    }
}

/// What an instruction wrote to memory, `size` bytes from `by` on.
fn stored(i: &Instruction, made: &Recording, step: usize, by: usize, size: usize) -> Source {
    let copy = |s: Option<Piece>| s.and_then(|s| s.part(by, size)).map_or(Source::Constant("0".into()), Source::Copy);
    let memory = || made.reads(step).first().map(|r| Piece::memory(r.0, r.2 as usize * made.reads(step).len()));
    let of = |k: u32| match immediate(i, k) {
        Some(v) => Source::Constant(v),
        None => copy(operand(i, k, made, step)),
    };
    use Mnemonic::*;
    if let Some(v) = fixed(i) {
        return Source::Constant(v);
    }
    match i.mnemonic() {
        _ if i.is_string_instruction() => match i.mnemonic() {
            Movsb | Movsw | Movsd | Movsq => copy(memory()),
            Stosb | Stosw | Stosd | Stosq => copy(Piece::register(Register::RAX)),
            _ => Source::Made(vec![]),
        },
        Push => of(0),
        Pop => copy(memory()),
        Xchg => copy((0..2).find(|k| i.op_kind(*k) == OpKind::Register).and_then(|k| Piece::register(i.op_register(k)))),
        Call => Source::Constant(String::new()),
        // What is stored there is written in another way, but it is the same number.
        Fst | Fstp => Source::Copy(Piece { place: Place::Register(Register::ST0, 0), size: 10 }),
        m if copies(m) && i.op_count() == 2 => of(1),
        _ => Source::Made(inputs(i, made, step)),
    }
}

/// Whether an instruction sets a place on the x87 stack, counted as before it.
fn moves_st(i: &Instruction, n: u32) -> bool {
    let mut info = InstructionInfoFactory::new();
    let r = Register::ST0 + n;
    match i.mnemonic() {
        Mnemonic::Fst | Mnemonic::Fstp => i.op0_kind() == OpKind::Register && i.op0_register() == r && n > 0,
        Mnemonic::Fxch => (0..i.op_count()).any(|k| i.op_register(k) == r),
        _ => info.info(i).used_registers().iter().any(|u| u.register() == r && matches!(u.access(), OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite)),
    }
}

/// What it was set to. `n` is below zero for what was put on top.
fn floated(i: &Instruction, made: &Recording, step: usize, n: i32) -> Source {
    use Mnemonic::*;
    let st = |n: u32| Source::Copy(Piece { place: Place::Register(Register::ST0 + n, 0), size: 10 });
    match i.mnemonic() {
        Fld => match operand(i, i.op_count() - 1, made, step) {
            Some(p) => Source::Copy(p),
            None => Source::Made(vec![]),
        },
        Fld1 => Source::Constant("1".into()),
        Fldz => Source::Constant("0".into()),
        Fldpi | Fldl2t | Fldl2e | Fldlg2 | Fldln2 => Source::Constant("a constant of the processor".into()),
        Fst | Fstp => st(0),
        Fxch => {
            let other = (0..i.op_count()).map(|k| i.op_register(k)).find(|r| *r != Register::ST0).unwrap_or(Register::ST1);
            st(if n == 0 { other.number() as u32 } else { 0 })
        }
        _ => Source::Made(inputs(i, made, step)),
    }
}

/// Whether a register is not as it was, or counts as set, after something ran unseen.
fn left(made: &Recording, step: usize, r: Register) -> bool {
    if r == Register::RAX {
        return true;
    }
    if r.is_gpr() {
        return made.state(step + 1).is_none_or(|s| s[r.number()] != made.registers(step)[r.number()]);
    }
    let wide = |n| made.wide(n, r);
    let upper = |n| made.wide(n, Register::YMM0 + r.number() as u32).filter(|_| !r.is_st());
    wide(step + 1).is_none() || wide(step) != wide(step + 1) || upper(step) != upper(step + 1)
}

/// What a call that ran over was handed, at most six things, and where each of them was. On the stack nobody
/// says how many there are, so there only what the recorded code has put there last counts.
fn handed(made: &Recording, step: usize) -> Vec<(u64, Place)> {
    let (s, size) = (made.registers(step), made.arch().ptr_size());
    // A thunk is jumped through with the way back on the stack already.
    let thunk = made.instruction(step).is_some_and(|i| i.is_jmp_near_indirect() || i.is_jmp_short_or_near());
    let top = s[4] + if thunk { size as u64 } else { 0 };
    let mut all: Vec<(u64, Place)> = if size == 8 { [1, 2, 8, 9].map(|k| (s[k], Place::Register(Register::RAX + k as u32, 0))).into() } else { vec![] };
    let writes = made.writes(0..step);
    while all.len() < 6 {
        let slot = top + (all.len() * size) as u64;
        let put = writes.iter().rev().take(256).find(|w| w.at < slot + size as u64 && w.range().end > slot);
        let Some(w) = put.filter(|w| w.at == slot && w.new.len() == size && made.blind(w.step as usize).is_none()) else { break };
        all.push((w.new.iter().rfold(0, |v, b| v << 8 | *b as u64), Place::Memory(slot)));
    }
    all
}

/// Whether a call that ran over may have written a byte without changing it: it has changed others near
/// or behind it that lie where the same pointer led.
fn rewrote(made: &Recording, step: usize, at: u64) -> bool {
    let handed = handed(made, step);
    let led = |va: u64| handed.iter().map(|a| a.0).filter(|a| va.checked_sub(*a).is_some_and(|by| by < NEAR)).max();
    led(at).is_some_and(|a| made.writes(step..step + 1).iter().any(|w| led(w.at) == Some(a) && w.range().end + CLOSE > at))
}

/// Where a copying function of the C library had these bytes from, and how many of them.
fn copied(made: &Recording, step: usize, who: &str, bytes: Range<u64>) -> Option<(u64, usize)> {
    if !matches!(who, "memcpy" | "memmove" | "RtlMoveMemory" | "RtlCopyMemory") {
        return None;
    }
    let [to, from, long] = handed(made, step).get(..3)?.first_chunk()?.map(|a| a.0);
    let (start, end) = (bytes.start.max(to), bytes.end.min(to + long));
    (start < end).then(|| (from + (start - to), (end - start) as usize))
}

/// The memory that the rounds of a repeated copy up to this write have filled, and the first of them.
fn rounds(made: &Recording, writes: &[Written], n: usize) -> (Range<u64>, usize) {
    let ip = made.ip(writes[n].step as usize);
    let (mut all, mut first) = (writes[n].range(), writes[n].step);
    for w in writes[..n].iter().rev() {
        let r = w.range();
        if made.ip(w.step as usize) != ip || w.step + 1 != first || (r.end != all.start && r.start != all.end) {
            break;
        }
        (all, first) = (all.start.min(r.start)..all.end.max(r.end), w.step);
    }
    (all, first as usize)
}

/// How an address is found again in the next run: from a module, through the pointers that led to it.
fn lasting(made: &Recording, step: usize, at: u64, deep: usize) -> Option<String> {
    let spot = made.spot(at);
    if let Some(m) = spot.module(made.modules()) {
        let plain = m.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
        let quoted = format!("\"{}\"", m.name.replace('\\', "\\\\").replace('"', "\\\""));
        let text = format!("{}+{:X}", if plain && !m.name.starts_with(|c: char| c.is_ascii_digit()) { &m.name } else { &quoted }, spot.offset);
        return Ask::parse(&text, made.arch().ptr_size() as u32 * 8).ok().map(|_| text);
    }
    let i = made.instruction(Some(step).filter(|s| *s < made.len())?)?;
    let base = i.memory_base();
    let (mut r, mut before) = (base.is_gpr().then(|| base.full_register())?, step);
    deep.checked_sub(1)?;
    // Back to where the pointer was read, past everything that only moved it on.
    loop {
        let (n, i, s) = (0..before).rev().find_map(|n| {
            let i = made.instruction(n).filter(|_| made.blind(n).is_none())?;
            match given(&i, made, n, &Piece { place: Place::Register(r, 0), size: made.arch().ptr_size() }) {
                Source::Kept => None,
                s => Some((n, i, s)),
            }
        })?;
        if (n..before).any(|k| made.blind(k).is_some()) && made.registers(before)[r.number()] != made.registers(n + 1)[r.number()] {
            return None;
        }
        match s {
            Source::Copy(Piece { place: Place::Memory(from), size }) if size == made.arch().ptr_size() && !matches!(i.mnemonic(), Mnemonic::Pop | Mnemonic::Leave) => {
                let value = made.registers(n + 1)[r.number()];
                let path = lasting(made, n, from, deep - 1)?;
                let by = at.wrapping_sub(value) as i64;
                return (by.unsigned_abs() < 1 << 32).then(|| match by {
                    0 => format!("[{path}]"),
                    _ => format!("[{path}]{}{:X}", if by < 0 { '-' } else { '+' }, by.unsigned_abs()),
                });
            }
            Source::Copy(Piece { place: Place::Register(from, 0), .. }) => (r, before) = (from, n),
            Source::Made(from) if matches!(i.mnemonic(), Mnemonic::Lea | Mnemonic::Add | Mnemonic::Sub | Mnemonic::Inc | Mnemonic::Dec) => match from[..] {
                [Piece { place: Place::Register(from, 0), .. }] if from != Register::RSP => (r, before) = (from, n),
                _ => return None,
            },
            _ => return None,
        }
    }
}

/// Instructions before `at` whose value for a register can get there.
fn setters(code: &[Instruction], at: usize, r: Register) -> Vec<usize> {
    let mut before: HashMap<u64, Vec<usize>> = HashMap::new();
    for (n, i) in code.iter().enumerate() {
        if !matches!(i.flow_control(), FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Return | FlowControl::Interrupt) {
            before.entry(i.next_ip()).or_default().push(n);
        }
        if matches!(i.flow_control(), FlowControl::UnconditionalBranch | FlowControl::ConditionalBranch) {
            before.entry(i.near_branch_target()).or_default().push(n);
        }
    }
    let (mut found, mut seen, mut next) = (BTreeSet::new(), HashSet::new(), vec![at]);
    let mut info = InstructionInfoFactory::new();
    while let Some(n) = next.pop() {
        for p in before.get(&code[n].ip()).into_iter().flatten().filter(|p| seen.insert(**p)).copied().collect::<Vec<_>>() {
            let i = &code[p];
            let call = matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) && matches!(r, Register::RAX | Register::RCX | Register::RDX | Register::R8 | Register::R9 | Register::R10 | Register::R11);
            let sets = |u: &iced_x86::UsedRegister| u.register().full_register() == r && matches!(u.access(), OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite | OpAccess::ReadCondWrite);
            if call || info.info(i).used_registers().iter().any(sets) {
                found.insert(p);
            } else {
                next.push(p);
            }
        }
    }
    found.into_iter().collect()
}

// ---- what an input reached

/// Steps that worked with bytes of `input`, or with something made from them.
pub fn reached(r: &Recording, input: &[Range<u64>]) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = vec![];
    let input = |va: u64| input.iter().any(|r| r.contains(&va));
    // Bytes that are made from it, and those that no longer are.
    let mut memory: HashMap<u64, bool> = HashMap::new();
    let (mut registers, mut flags): (HashSet<Register>, bool) = (HashSet::new(), false);
    let mut info = InstructionInfoFactory::new();
    let reads = |a: OpAccess| matches!(a, OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite);
    let writes = |a: OpAccess| matches!(a, OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite);
    let whole = |r: Register| match Piece::register(r)?.place {
        Place::Register(r, _) => Some(r),
        _ => None,
    };
    for n in 0..r.len() {
        let Some(i) = r.instruction(n) else {
            // Without its code there is only what it read.
            if r.reads(n).iter().any(|a| (a.0..a.0 + a.2 as u64).any(|va| memory.get(&va).copied().unwrap_or(input(va)))) {
                extend(&mut out, n as u32);
            }
            continue;
        };
        let from = |va: &u64| memory.get(va).copied().unwrap_or(input(*va));
        let used = info.info(&i).used_registers();
        let took = fixed(&i).is_none()
            && (r.reads(n).iter().any(|a| (a.0..a.0 + a.2 as u64).any(|va| from(&va)))
                || !carry(&i) && used.iter().any(|u| reads(u.access()) && whole(u.register()).is_some_and(|w| registers.contains(&w)))
                || flags && i.rflags_read() != 0);
        // Whoever is handed the input, or where it lies, gives back something made from it.
        let blind = r.blind(n).is_some();
        let holds = |p: Place| match p {
            Place::Register(r, _) => registers.contains(&r),
            Place::Memory(at) => from(&at),
        };
        let handed = blind && handed(r, n).into_iter().take(4).any(|(v, place)| from(&v) || holds(place));
        if took || handed {
            extend(&mut out, n as u32);
        }
        let made = took || handed;
        for w in r.writes(n..n + 1) {
            for va in w.range() {
                // What is written to the input from outside is the input.
                memory.insert(va, if blind { made || input(va) } else { made });
            }
        }
        for u in used.iter().filter(|u| writes(u.access())) {
            // An address that only moves on is none of the input's.
            let Some(w) = whole(u.register()).filter(|w| *w != Register::RSP) else { continue };
            if made {
                registers.insert(w);
            } else if u.register().size() >= 4 && !matches!(u.access(), OpAccess::CondWrite | OpAccess::ReadCondWrite) {
                registers.remove(&w);
            }
        }
        if blind {
            [Register::RAX, Register::RCX, Register::RDX, Register::R8, Register::R9, Register::R10, Register::R11].iter().for_each(|w| _ = registers.remove(w));
            if handed {
                registers.insert(Register::RAX);
            }
        }
        if i.rflags_modified() != 0 {
            flags = made;
        }
    }
    out
}

fn extend(out: &mut Vec<Range<u32>>, n: u32) {
    match out.last_mut() {
        Some(r) if r.end == n => r.end += 1,
        _ => out.push(n..n + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::{super::{image::{Arch, Image, Section}, know::Knowledge, phrase::plain, seen::Store}, *};
    use crate::{
        core::buffer::Buffer,
        dbg::{Batch, Entry, Module, Register as Shown, Spot, Status, View, journal::Journal, moment::Moment, recording::{Ended, IP, StepOf}},
    };
    use std::sync::Arc;

    const AX: usize = 0;
    const CX: usize = 1;
    const BX: usize = 3;

    /// Steps as somebody would write them down: what an instruction read and wrote, and what became of the registers.
    struct Made {
        made: Recording,
        now: [u64; 18],
        wide: Vec<(Register, u128)>,
    }

    impl Made {
        fn new() -> Self {
            let mut now = [0; 18];
            (now[4], now[IP]) = (0x8000, 0x1000);
            Self { made: Recording::begin(Arch::X64, 1), now, wide: vec![] }
        }
        fn step(&mut self, code: &[u8], reads: &[(u64, u64, u8)], writes: &[(u64, u64)], sets: &[(usize, u64)]) -> &mut Self {
            let writes = writes.iter().map(|w| (w.0, [0; 8].into(), w.1.to_le_bytes().into())).collect();
            let s = StepOf { ip: self.now[IP], registers: self.now, wide: self.wide.clone(), reads: reads.into(), writes, blind: None };
            self.made.push(s, code);
            self.now[IP] += code.len() as u64;
            sets.iter().for_each(|s| self.now[s.0] = s.1);
            self
        }
        /// `call [rip+0]` that runs over.
        fn blind(&mut self, who: &str, writes: &[(u64, &[u8])], sets: &[(usize, u64)]) -> &mut Self {
            let writes = writes.iter().map(|w| (w.0, vec![0; w.1.len()].into(), w.1.into())).collect();
            self.made.push(StepOf { ip: self.now[IP], registers: self.now, blind: Some(who.into()), writes, ..Default::default() }, &[0xFF, 0x15, 0, 0, 0, 0]);
            self.now[IP] += 6;
            sets.iter().for_each(|s| self.now[s.0] = s.1);
            self
        }
        fn end(mut self) -> Recording {
            self.made.leave(self.now, vec![], [], 5);
            let modules = [Module { name: "demo.exe".into(), base: 0x1000, size: 0x6000, ..Default::default() }];
            self.made.end(modules.into(), Ended::Asked);
            self.made
        }
    }

    /// The program as it stands after a recording.
    fn after(thread: u32) -> Moment {
        Moment::now(Arc::new(View { status: Status::Stopped(crate::dbg::Reason::Step), stop: 5, thread, ..Default::default() }), Arc::new(()))
    }

    fn ask(r: Option<&Recording>, moment: &Moment, journal: &Journal, image: Option<(&Arc<Image>, &[u8])>, want: Want) -> (Vec<(How, String)>, bool, Option<String>) {
        let (know, store, buffer) = (Knowledge::default(), Store::default(), Buffer::from_vec(image.map_or(vec![], |i| i.1.into())));
        let ev = Evidence { know: &know, image: image.map(|i| i.0), snap: buffer.view(), slide: 0, moment: Some(moment), modules: &[], journal, recording: r, store: &store };
        let (all, exact) = origin(&ev, &want);
        (all.iter().map(|c| (c.kind, plain(&c.text))).collect(), exact, path(&all))
    }

    #[track_caller]
    fn tells(m: Made, want: Want, exact: bool, says: &[(How, &str)]) -> Option<String> {
        let r = m.end();
        let (all, is, path) = ask(Some(&r), &after(1), &Journal::default(), None, want);
        assert_eq!(all.iter().map(|a| (a.0, &*a.1)).collect::<Vec<_>>(), says);
        assert_eq!(is, exact);
        path
    }

    const RAX: Want = Want::Register(0);
    use How::*;

    #[test]
    fn through_the_stack_and_registers() {
        let mut m = Made::new();
        m.step(&[0x89, 0xC8], &[], &[], &[(AX, 7)]) // mov eax, ecx
            .step(&[0x50], &[], &[(0x7FF8, 7)], &[(4, 0x7FF8)]) // push rax
            .step(&[0x90], &[], &[], &[])
            .step(&[0x31, 0xC0], &[], &[], &[(AX, 0)]) // xor eax, eax
            .step(&[0x5B], &[(0x7FF8, 7, 8)], &[], &[(BX, 7), (4, 0x8000)]) // pop rbx
            .step(&[0x48, 0x89, 0xD8], &[], &[], &[(AX, 7)]); // mov rax, rbx
        m.now[CX] = 7;
        tells(m, RAX, true, &[(Copied, "rbx"), (Copied, "popped from the stack"), (Written, "written at demo.exe+2 from rax"), (Copied, "ecx"), (Outside, "rcx already when the recording began")]);
    }

    #[test]
    fn constants_and_sums() {
        let mut m = Made::new();
        m.step(&[0xB8, 0x2A, 0, 0, 0], &[], &[], &[(AX, 42)]);
        tells(m, RAX, true, &[(Constant, "always 0x2A")]);
        // Two things went into it, and neither is where it came from.
        let mut m = Made::new();
        m.step(&[0x01, 0xC8], &[], &[], &[(AX, 3)]);
        tells(m, RAX, true, &[(Computed, "computed by add eax, ecx")]);
        // With a constant there is only one.
        let mut m = Made::new();
        m.step(&[0x31, 0xC9], &[], &[], &[]).step(&[0x8D, 0x41, 4], &[], &[], &[(AX, 4)]);
        assert_eq!(tells(m, RAX, true, &[(Computed, "computed by lea eax, [rcx+4]"), (Constant, "always 0")]), None);
    }

    /// `mov` to 8 or 16 bits leaves the rest of a register, one to 32 clears it.
    #[test]
    fn parts_of_a_register() {
        let mut m = Made::new();
        m.step(&[0xB8, 0, 1, 0, 0], &[], &[], &[(AX, 0x100)]).step(&[0x88, 0xC8], &[], &[], &[(AX, 0x107)]);
        tells(m, RAX, true, &[(Copied, "cl in part"), (Outside, "rcx already when the recording began")]);
    }

    #[test]
    fn a_global_gives_a_lasting_path() {
        let mut m = Made::new();
        m.step(&[0x48, 0x8B, 0x05, 0xF9, 0x1F, 0, 0], &[(0x3000, 0x9000, 8)], &[], &[(AX, 0x9000)]) // mov rax, [demo.exe+2000]
            .step(&[0x48, 0x8D, 0x58, 0x10], &[], &[], &[(BX, 0x9010)]) // lea rbx, [rax+10]
            .step(&[0x8B, 0x43, 8], &[(0x9018, 5, 4)], &[], &[(AX, 5)]); // mov eax, [rbx+8]
        let path = tells(m, RAX, true, &[(Copied, "[rbx+8]"), (Global, "there already, found again at dword [[demo.exe+2000]+18]")]);
        assert_eq!(path.as_deref(), Some("dword [[demo.exe+2000]+18]"));
        assert!(Ask::parse(&path.unwrap(), 64).is_ok());
    }

    #[test]
    fn what_ran_unseen_is_named() {
        let mut m = Made::new();
        m.blind("recv", &[], &[(AX, 12)]);
        tells(m, RAX, true, &[(Result, "result of recv")]);

        let load = |m: &mut Made, v: u64| _ = m.step(&[0x8B, 0x03], &[(0x9000, v, 4)], &[], &[(AX, v)]); // mov eax, [rbx]
        // The page was known before, so the write was found.
        let mut m = Made::new();
        load(&mut m, 0);
        m.blind("recv", &[(0x9001, &[1])], &[]);
        load(&mut m, 0x100);
        tells(m, RAX, true, &[(Copied, "[rbx]"), (Result, "written while recv ran")]);
        // It was not, so nobody can tell.
        let mut m = Made::new();
        m.blind("recv", &[], &[]);
        load(&mut m, 0x100);
        tells(m, RAX, false, &[(Copied, "[rbx]"), (Unknown, "there already when first read, perhaps from recv")]);
        // What a copying function copied has not come from there.
        let mut m = Made::new();
        load(&mut m, 0);
        (m.now[1], m.now[2], m.now[8]) = (0x9000, 0x5000, 16);
        m.step(&[0x89, 0x0D, 0, 0, 0, 0], &[], &[(0x5000, 9)], &[]);
        m.blind("memcpy", &[(0x9000, &[9])], &[]);
        load(&mut m, 9);
        tells(m, RAX, true, &[(Copied, "[rbx]"), (Copied, "copied by memcpy"), (Written, "written at demo.exe+2 from ecx"), (Outside, "rcx already when the recording began")]);
    }

    #[test]
    fn what_changed_outside_ends_it() {
        let mut m = Made::new();
        m.step(&[0x89, 0x0B], &[], &[(0x9000, 1)], &[]) // mov [rbx], ecx
            .step(&[0x8B, 0x03], &[(0x9000, 2, 4)], &[], &[(AX, 2)]);
        tells(m, RAX, true, &[(Copied, "[rbx]"), (Outside, "changed outside the recording's sight after demo.exe+0")]);
    }

    /// What changed between two reads did so in between, whoever did it.
    #[test]
    fn what_was_read_before_is_not_forgotten() {
        let load = |m: &mut Made, v: u64| _ = m.step(&[0x8B, 0x03], &[(0x9000, v, 4)], &[], &[(AX, v)]); // mov eax, [rbx]
        let mut m = Made::new();
        [1, 1, 2, 2].into_iter().for_each(|v| load(&mut m, v));
        tells(m, RAX, true, &[(Copied, "[rbx]"), (Outside, "changed outside the recording's sight after demo.exe+2")]);
        // Also between the moment it is looked at and the moment the instruction does so.
        let mut m = Made::new();
        m.step(&[0x8B, 0x03], &[(0x9000, 1, 4)], &[], &[(AX, 2)]);
        tells(m, RAX, true, &[(Copied, "[rbx]"), (Outside, "changed outside the recording's sight after demo.exe+0")]);
        // A call that was not compared there may have done it, but not once the value had been seen.
        for (late, says) in [(false, "there already when first read, perhaps from recv"), (true, "there already when the recording began")] {
            let mut m = Made::new();
            if late {
                load(&mut m, 2);
            }
            m.made.missed(0x9000..0x9001);
            m.blind("recv", &[], &[]);
            load(&mut m, 2);
            tells(m, RAX, late, &[(Copied, "[rbx]"), (if late { Outside } else { Unknown }, says)]);
        }
    }

    /// Only the bytes that a call changes are seen, not the zeros that it wrote over zeros.
    #[test]
    fn a_call_that_left_it_as_it_was_is_named() {
        let chain = |handed: u64, changed: u64, exact, says: &str| {
            let mut m = Made::new();
            m.step(&[0x48, 0x89, 0x0B], &[], &[(0x9000, 0)], &[]); // mov [rbx], rcx
            m.now[1] = handed;
            m.blind("recv", &[(changed, &[1])], &[]);
            m.step(&[0x8B, 0x43, 4], &[(0x9004, 0, 4)], &[], &[(AX, 0)]); // mov eax, [rbx+4]
            tells(m, RAX, exact, &[(Copied, "[rbx+4]"), (Written, says), (Outside, "rcx already when the recording began")]);
        };
        let (alone, both) = ("written at demo.exe+0 from rcx", "written at demo.exe+0 from rcx, or by recv, which left it as it was");
        chain(0x9000, 0x9000, false, both);
        chain(0x9000, 0x9800, false, both);
        // Something else that was handed over too, or that lies far behind it.
        chain(0x9100, 0x9100, true, alone);
        chain(0x8000, 0x8001, true, alone);
    }

    /// `rax` was put together by two writes of four bytes, `ecx` below and `edx` above.
    fn halves() -> Made {
        let mut m = Made::new();
        (m.now[CX], m.now[2]) = (0x11, 0x22);
        let half = |v: u32| v.to_le_bytes().into();
        for (at, v, code) in [(0x9000, 0x11, [0x89, 0x0B, 0x90]), (0x9004, 0x22, [0x89, 0x53, 0x04])] {
            let code = &code[..if at == 0x9000 { 2 } else { 3 }];
            m.made.push(StepOf { ip: m.now[IP], registers: m.now, writes: vec![(at, half(0), half(v))], ..Default::default() }, code);
            m.now[IP] += code.len() as u64;
        }
        m.step(&[0x48, 0x8B, 0x03], &[(0x9000, 0x22_0000_0011, 8)], &[], &[(AX, 0x22_0000_0011)]); // mov rax, [rbx]
        m
    }

    #[test]
    fn a_shift_takes_the_bytes_along() {
        let way = |code: &[u8], text: &str, exact, from: Option<&str>| {
            let mut m = halves();
            m.step(code, &[], &[], &[]);
            let r = m.end();
            let (all, is, _) = ask(Some(&r), &after(1), &Journal::default(), None, RAX);
            assert_eq!((&*all[0].1, is), (text, exact), "{all:?}");
            let found = all.iter().find(|a| a.0 == Written).map(|a| a.1.as_str());
            assert_eq!(found, from, "{all:?}");
        };
        way(&[0x48, 0xC1, 0xE8, 0x20], "computed by shr rax, 0x20", true, Some("written at demo.exe+2 from edx"));
        way(&[0x48, 0xC1, 0xF8, 0x28], "computed by sar rax, 0x28", true, Some("written at demo.exe+2 from edx"));
        // Of eight bytes shifted up the lower half is left.
        way(&[0x48, 0xC1, 0xE0, 0x20], "computed by shl rax, 0x20", true, Some("written at demo.exe+0 from ecx"));
        way(&[0xC1, 0xE8, 0x10], "computed by shr eax, 0x10", true, Some("written at demo.exe+0 from ecx"));
        // Not by whole bytes, or around the end: which half matters is not known.
        way(&[0x48, 0xC1, 0xE8, 0x21], "computed by shr rax, 0x21", false, Some("written at demo.exe+2 from edx in part"));
        way(&[0x48, 0xC1, 0xC0, 0x20], "computed by rol rax, 0x20", false, Some("written at demo.exe+2 from edx in part"));
    }

    #[test]
    fn some_results_depend_on_the_flags_alone() {
        // neg ecx; sbb rax, rax
        let mut m = Made::new();
        m.step(&[0x8B, 0x03], &[(0x9000, 9, 4)], &[], &[(AX, 9)]).step(&[0xF7, 0xD9], &[], &[], &[]).step(&[0x48, 0x19, 0xC0], &[], &[], &[(AX, u64::MAX)]);
        tells(m, RAX, true, &[(Computed, "computed by sbb rax, rax"), (Computed, "decided by neg ecx"), (Outside, "rcx already when the recording began")]);
        // cmp ecx, edx; sete al, where two things were compared.
        let mut m = Made::new();
        m.step(&[0x39, 0xD1], &[], &[], &[]).step(&[0x0F, 0x94, 0xC0], &[], &[], &[(AX, 1)]);
        tells(m, RAX, true, &[(Computed, "computed by sete al"), (Computed, "decided by cmp ecx, edx")]);
        // adc eax, 0 has two sources.
        let mut m = Made::new();
        m.step(&[0x83, 0xD0, 0], &[], &[], &[(AX, 1)]);
        tells(m, RAX, true, &[(Computed, "computed by adc eax, 0")]);
    }

    #[test]
    fn some_results_depend_on_nothing() {
        for (code, says) in [(&[0x83, 0xC8, 0xFF][..], "always 0xFFFFFFFF"), (&[0x83, 0xE0, 0], "always 0"), (&[0x48, 0x83, 0xC8, 0xFF], "always 0xFFFFFFFFFFFFFFFF")] {
            let mut m = Made::new();
            m.step(code, &[], &[], &[]);
            tells(m, RAX, true, &[(Constant, says)]);
        }
        // As wide as what they were written to: mov qword [rbx], -1; push -1; and dword [rbx], 0.
        for (code, v, says) in [(&[0x48, 0xC7, 0x03, 0xFF, 0xFF, 0xFF, 0xFF][..], u64::MAX, "always 0xFFFFFFFFFFFFFFFF"), (&[0x6A, 0xFF], u64::MAX, "always 0xFFFFFFFFFFFFFFFF"), (&[0x83, 0x23, 0], 0, "always 0")] {
            let mut m = Made::new();
            m.step(code, &[], &[(0x9000, v)], &[]).step(&[0x48, 0x8B, 0x03], &[(0x9000, v, 8)], &[], &[(AX, v)]);
            tells(m, RAX, true, &[(Copied, "[rbx]"), (Written, "written at demo.exe+0"), (Constant, says)]);
        }
    }

    /// Without the bytes of the code there are only the numbers, and it says so.
    #[test]
    fn without_code_only_a_change_is_seen() {
        let step = |ip, ax| StepOf { ip, registers: std::array::from_fn(|i| if i == AX { ax } else { 0 }), ..Default::default() };
        let mut r = Recording::of(Arch::X64, [].into(), 1, vec![step(1, 0), step(2, 5), step(3, 5)], Ended::Asked);
        r.leave(step(4, 5).registers, vec![], [], 5);
        let (all, exact, _) = ask(Some(&r), &after(1), &Journal::default(), None, RAX);
        assert_eq!((all, exact), (vec![(Unknown, "set at 1".into())], false));
    }

    #[test]
    fn it_ends_after_twelve_places() {
        let mut m = Made::new();
        for _ in 0..20 {
            m.step(&[0x48, 0x89, 0xC8], &[], &[], &[]).step(&[0x48, 0x89, 0xC1], &[], &[], &[]);
        }
        let r = m.end();
        assert_eq!(ask(Some(&r), &after(1), &Journal::default(), None, RAX).0.len(), 12);
    }

    /// A recording says nothing about another thread, or about what the program did later.
    #[test]
    fn a_recording_answers_only_for_itself() {
        let mut m = Made::new();
        m.step(&[0xB8, 0x2A, 0, 0, 0], &[], &[], &[(AX, 42)]);
        let r = m.end();
        assert!(!ask(Some(&r), &after(2), &Journal::default(), None, RAX).1);
        let mut later = after(1);
        Arc::make_mut(&mut later.view).stop = 6;
        assert_eq!(ask(Some(&r), &later, &Journal::default(), None, RAX).0, []);
    }

    #[test]
    fn without_a_recording_the_last_writer_is_asked() {
        struct Eight;
        impl Memory for Eight {
            fn read(&self, _: u64, out: &mut [u8]) -> usize {
                out.fill(0);
                out[0] = 8;
                out.len()
            }
        }
        let what = |new| What::Access { write: true, size: 4, address: 0x100, to: None, base: None, frame: None, old: None, new, writer: crate::dbg::Writer::Known };
        let journal = |new| {
            let mut j = Journal::default();
            j.push(&Batch { entries: vec![Entry::of(0, Spot::bare(0x40), what(new))], ..Default::default() });
            j
        };
        let m = Moment { memory: Arc::new(Eight), ..after(1) };
        assert_eq!(ask(None, &m, &journal(8), None, Want::Memory(0x100..0x104)), (vec![(Written, "40 wrote to 100".into())], false, None));
        // Somebody has written there since.
        assert_eq!(ask(None, &m, &journal(9), None, Want::Memory(0x100..0x104)).0, []);
    }

    #[test]
    fn the_code_alone_is_worked_out() {
        // 00 test ecx,ecx; 02 je 09; 04 mov ebx,1; 09 mov rdx,rdi; 0C mov rax,rdx; 0F nop; 10 mov rcx,rbx; 13 nop
        let code = [0x85, 0xC9, 0x74, 5, 0xBB, 1, 0, 0, 0, 0x48, 0x89, 0xFA, 0x48, 0x89, 0xD0, 0x90, 0x48, 0x89, 0xD9, 0x90];
        let section = Section { name: ".text".into(), va: 0x1000, vsize: 20, offset: 0, size: 20, read: true, exec: true, ..Default::default() };
        let symbol = crate::re::image::Symbol { va: 0x1000, name: "work".into(), ..Default::default() };
        let image = Arc::new(Image::live(Arch::X64, 0x1000, None, vec![section], vec![symbol]));
        let at = |ip: u64| Moment::now(Arc::new(View { registers: vec![Shown { name: "rip", group: crate::dbg::Group::General, value: ip.into(), size: 8, changed: false }].into(), ..Default::default() }), Arc::new(()));
        let says = |ip, n| ask(None, &at(ip), &Journal::default(), Some((&image, &code)), Want::Register(n));
        assert_eq!(says(0x100F, 0), (vec![(Copied, "rdx".into()), (Copied, "rdi".into()), (Outside, "rdi as the function got it".into())], false, None));
        // Only one of the ways there sets it, so what it says is where it may have been set.
        let (all, exact, _) = says(0x1013, 1);
        assert_eq!((all.len(), all[0].0, exact), (2, Copied, false));
        assert_eq!(all[1].0, Constant);
    }

    #[test]
    fn what_the_input_reached() {
        let mut m = Made::new();
        m.step(&[0x8B, 0x03], &[(0x9000, 5, 4)], &[], &[(AX, 5)]) // 0 mov eax, [rbx]
            .step(&[0x31, 0xC9], &[], &[], &[]) // 1 xor ecx, ecx
            .step(&[0x01, 0xC1], &[], &[], &[(CX, 5)]) // 2 add ecx, eax
            .step(&[0x31, 0xC0], &[], &[], &[(AX, 0)]) // 3 xor eax, eax
            .step(&[0x89, 0x4B, 0x10], &[], &[(0x9010, 5)], &[]) // 4 mov [rbx+10], ecx
            .step(&[0x89, 0xC2], &[], &[], &[]) // 5 mov edx, eax
            .step(&[0x83, 0x7B, 0x10, 5], &[(0x9010, 5, 4)], &[], &[]) // 6 cmp [rbx+10], 5
            .step(&[0x74, 0], &[], &[], &[]) // 7 je
            .step(&[0x89, 0x43, 0x10], &[], &[(0x9010, 0)], &[]) // 8 mov [rbx+10], eax
            .step(&[0x8B, 0x43, 0x10], &[(0x9010, 0, 4)], &[], &[]); // 9 mov eax, [rbx+10]
        let r = m.end();
        assert_eq!(reached(&r, &[0x9000..0x9001]), [0..1, 2..3, 4..5, 6..8]);
        assert_eq!(reached(&r, &[0x9100..0x9200]), []);
        assert_eq!(reached(&r, &[]), []);
    }
}
