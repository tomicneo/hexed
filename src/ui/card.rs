//! The card beside what the pointer rests on. For a byte: which field it is, what it says and why.
//! For an instruction or one of its operands: everything that did not fit into the row.
use super::{doc::Doc, dock, parts::{self, Found, Part}, remark, theme::*, widgets::*};
use crate::{
    dbg::{What, Writer},
    re::{
        call,
        disasm::{Flow, Insn},
        eval::{self, Goes, Naming, Operand, Values},
        evidence::{self, Evidence},
        heap,
        phrase::{Link, Tone, Word},
        types::{Env, Origin, read},
    },
};
use eframe::egui::{Color32, FontId, Sense, Ui, vec2};
use iced_x86::Register;

struct Line {
    text: String,
    color: Color32,
    font: FontId,
}

/// Everything known about the byte at `at` that its own digits do not show.
fn about(doc: &Doc, at: u64) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    let mut say = |text: String, color: Color32, font: FontId| {
        if !text.is_empty() {
            out.push(Line { text, color, font });
        }
    };
    let marks = doc.know.marks.at(at);
    if let Some(m) = marks.last() {
        let (path, _) = dock::field_path(doc, at).unwrap_or_default();
        say(path, TEXT(), mono(12.0));
        let env = doc.env();
        if let Some(p) = read::place(&doc.know.types, &m.ty, m.range.start, at) {
            say(read::value_in(&env, &p), LINK(), mono(12.0));
        }
        let guess = (m.confidence * 100.0).round();
        let why = match m.origin {
            Origin::User => String::new(),
            // How sure the program itself makes it is not a guess in percent.
            Origin::Seen => m.why.clone(),
            _ if m.confidence >= 1.0 => m.why.clone(),
            _ if m.why.is_empty() => format!("A guess, {guess}% sure"),
            _ => format!("{}, {guess}% sure", m.why),
        };
        say(why, DIM(), ui(11.5));
    }
    if let Some((_, note)) = doc.know.notes.range(..=at).next_back().filter(|(o, _)| **o == at) {
        say(note.clone(), TEXT(), ui(11.5));
    }
    if let Some(p) = doc.points.iter().find(|p| (p.at..p.at + p.watch.unwrap_or(1)).contains(&at)) {
        let kind = match (p.watch, p.conditional) {
            (Some(_), _) => "Breakpoint on these bytes",
            _ if p.logs => "Breakpoint that only logs",
            (None, true) => "Breakpoint with a condition",
            (None, false) => "Breakpoint",
        };
        say(if p.on { kind.into() } else { format!("{kind}, off") }, STOP(), ui(11.5));
    }
    if doc.next == Some(at) {
        say("The program goes on here".into(), HERE(), ui(11.5));
    } else if doc.changed(at) {
        say("Changed since the last stop".into(), MOVED(), ui(11.5));
    }
    // Where it is comes last, and only when there is something to add to.
    if !out.is_empty()
        && let Some(n) = doc.va(at).and_then(|va| doc.image.as_ref()?.locate(va))
    {
        out.push(Line { text: n, color: FAINT(), font: mono(11.0) });
    }
    out
}

pub fn show(ui: &mut Ui, doc: &Doc, at: u64) {
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.set_max_width(420.0);
    for l in about(doc, at) {
        let g = galley(ui, &l.text, l.font, l.color, 410.0);
        let (r, _) = ui.allocate_exact_size(vec2(g.size().x, g.size().y), Sense::hover());
        ui.painter().galley(r.min, g, l.color);
    }
}

/// Lines on the card of an instruction.
const MOST: usize = 6;
/// Operands or arguments that have room in the inspector.
pub(super) const SLOTS: usize = 4;

fn quiet(text: impl Into<String>) -> Word {
    Word::new(text, Tone::Quiet)
}

/// What is known about an instruction, or one of its `slots`, as at most 6 lines. Called for the row
/// of the listing under the pointer, and for the operands in the inspector.
pub fn of(ev: &Evidence, i: &Insn, operand: Option<usize>) -> Vec<Vec<Word>> {
    let mut out = match operand {
        Some(n) => slots(ev, i).get(n).map_or(vec![], |o| about_operand(ev, o)),
        None => about_row(ev, i),
    };
    out.truncate(MOST);
    out
}

fn about_row(ev: &Evidence, i: &Insn) -> Vec<Vec<Word>> {
    let va = i.va.wrapping_add(ev.slide);
    let mut out = vec![vec![Word::new(format!("{va:X}"), Tone::Number), quiet("  "), Word::new(i.text(), Tone::Text)]];
    let next = is_next(ev, i);
    let said = remark::of(ev, i, next).unwrap_or_default();
    let call = whole_call(ev, i, va);
    let once = call.is_some() && ev.recording.is_some_and(|r| r.at(va).len() == 1);
    if let Some(c) = call {
        out.push(c);
    } else if !said.words.is_empty() {
        out.push(said.words);
    }
    if let Some(r) = ev.recording
        && let steps = r.at(va)
        && !steps.is_empty()
        && !once
    {
        let mut line = vec![];
        for &step in steps.iter().take(5) {
            let was = remark::made(ev, i, step as usize);
            if let Some(w) = was.first() {
                let w = Word::new(w.text.trim_start_matches("= "), w.tone).to(Link::Spot(ev.journal.spot(va), Some(step)));
                line.extend([quiet(if line.is_empty() { "" } else { ", " }), w]);
            }
        }
        if steps.len() > 5 {
            line.push(quiet(format!(", {} more", commas(steps.len() as u64 - 5))));
        }
        out.push(line);
    }
    let operands = slots(ev, i);
    if next {
        let mut line = vec![];
        for o in operands.iter().filter(|o| o.value.is_some()) {
            line.extend([quiet(if line.is_empty() { "" } else { ", " }), Word::new(called(o), Tone::Name), quiet(" = "), Word::new(format!("{:X}", o.value.unwrap()), Tone::Number)]);
        }
        out.push(line);
    }
    if let Some(t) = i.target {
        out.push(there(ev, t).unwrap_or_default());
    }
    out.extend(said.more.into_iter().map(|l| vec![quiet(l)]));
    let facts = ev.code(i.va).map(|c| &c.1.print).or_else(|| ev.marked(i.va).map(|m| &m.1.print));
    if facts.is_some_and(|p| !ev.undisturbed(i.va, p)) {
        out.push(vec![quiet("Seen before the code around it was changed")]);
    }
    if let Some(o) = operands.iter().find(|o| o.address.is_some()) {
        out.push(writer(ev, o).unwrap_or_default());
    }
    out.retain(|l| !l.is_empty());
    out
}

/// The last call that a recording has of a row, with what it was given and what came back. That leads to its step.
fn whole_call(ev: &Evidence, i: &Insn, va: u64) -> Option<Vec<Word>> {
    let step = remark::last(ev, i).filter(|_| i.flow == Flow::Call)?;
    let mut out = remark::called(ev, i, step, false)?;
    let last = out.last_mut().filter(|w| w.tone != Tone::Quiet);
    last.into_iter().for_each(|w| w.link = Some(Link::Spot(ev.journal.spot(va), Some(step as u32))));
    Some(out)
}

/// What an operand is called and what it holds, each on a line of its own.
fn about_operand(ev: &Evidence, o: &Operand) -> Vec<Vec<Word>> {
    let mut out = vec![];
    let mut first = vec![Word::new(called(o), Tone::Name)];
    if let Some(v) = o.value {
        first.push(quiet(" "));
        first.extend(remark::worth(ev, v));
    } else if let Some((v, note)) = o.address.and_then(|a| elsewhere(ev, a, o.size)) {
        first.extend([quiet(" = "), Word::new(format!("{v:X}"), Tone::Number)]);
        out.push(vec![quiet(note)]);
    }
    out.insert(0, first);
    // The field, and how the instruction says it.
    if o.name.as_ref().is_some_and(|n| *n != o.text) {
        out.push(vec![quiet(&o.text)]);
    }
    let Some(at) = o.address else {
        out.extend(o.value.and_then(|v| block(ev, v)));
        return out;
    };
    let mut line = vec![quiet("at "), Word::new(format!("{at:X}"), Tone::Number).to(Link::Address(at))];
    if let Some(n) = ev.name(at).filter(|n| Some(n) != o.name.as_ref()) {
        line.extend([quiet(" "), Word::new(n, Tone::Name)]);
    }
    out.push(line);
    out.extend(block(ev, at));
    out.extend(there(ev, at.wrapping_sub(ev.slide)).filter(|_| o.size > 0));
    out.extend(writer(ev, o));
    out
}

/// What a part of an instruction is, for the card beside it. The last line says what a click does where
/// that is not plain.
pub(super) fn held(ev: &Evidence, part: &Part, f: &Found) -> Vec<Vec<Word>> {
    let mut out = about_operand(ev, &f.operand);
    if let Some(ty) = &f.ty {
        out.insert(1, vec![quiet(ty)]);
    }
    let two = !matches!(part.kind, parts::Kind::Register(_)) && f.holds.is_some();
    let then = f.now && !f.next;
    out.truncate(MOST - then as usize - two as usize);
    if then {
        out.push(vec![quiet("As it is now, not when this ran")]);
    }
    if two {
        out.push(vec![quiet("Click the name for what it holds, the brackets for where it is")]);
    }
    out
}

/// What the document has at an address: its type, and what that says.
fn there(ev: &Evidence, va: u64) -> Option<Vec<Word>> {
    let image = ev.image?;
    let at = image.va_to_offset(va)?;
    let m = ev.know.marks.innermost(at)?;
    let env = Env { snap: ev.snap, types: &ev.know.types, image: Some(image), big_endian: image.big_endian }.at(at);
    let p = read::place(env.types, &m.ty, m.range.start, at)?;
    let name = if m.name.is_empty() { image.locate(va).unwrap_or_default() } else { m.name.clone() };
    let name = if p.path.is_empty() || name.is_empty() { format!("{name}{}", p.path) } else { format!("{name}.{}", p.path) };
    let mut out = if name.is_empty() { vec![] } else { vec![Word::new(name, Tone::Name), quiet(": ")] };
    out.push(Word::new(read::name(&p.ty), Tone::Plain));
    let value = read::value_in(&env, &p);
    if !value.is_empty() {
        out.extend([quiet(" = "), Word::new(value, Tone::Number)]);
    }
    Some(out)
}

/// A value that explains nothing, and why: that of the file, or that of now while an earlier moment is
/// looked at.
fn elsewhere(ev: &Evidence, at: u64, size: u8) -> Option<(u64, &'static str)> {
    let mut b = [0; 8];
    let out = b.get_mut(..size as usize).filter(|b| !b.is_empty())?;
    let (n, note) = match ev.moment {
        Some(m) if !m.sure(at..at + size as u64) => (m.memory.read(at, out), "In memory now, not then"),
        Some(_) => return None,
        None => (evidence::bytes(ev.image?, ev.snap, at.wrapping_sub(ev.slide), out), "In the file"),
    };
    (n == size as usize).then_some((u64::from_le_bytes(b), note))
}

/// The heap block around an address.
fn block(ev: &Evidence, va: u64) -> Option<Vec<Word>> {
    Some(vec![match heap::whose(ev, va)? {
        heap::Block::In { start, size, free } => Word::new(format!("{}heap, {} bytes, +{:X} inside", if free { "freed " } else { "" }, commas(size), va - start), if free { Tone::Bad } else { Tone::Quiet }),
        heap::Block::Unknown => quiet("heap, block unknown"),
    }])
}

/// Who wrote what is there now, as far as anything watched.
fn writer(ev: &Evidence, o: &Operand) -> Option<Vec<Word>> {
    let at = o.address.filter(|_| ev.moment.is_some() && o.size > 0)?;
    let e = ev.journal.writer(at..at + o.size as u64).filter(|e| remark::happened(ev, e))?;
    let What::Access { address, size, new, writer, .. } = e.what else { return None };
    // Something that nobody watched has written there since.
    if (address, size) == (at, o.size) && o.value.is_some_and(|v| v != new) {
        return None;
    }
    let place = e.at.address(&ev.journal.modules);
    Some(vec![
        quiet(match writer {
            _ if e.forced => "Last changed by you or by hexed at ",
            Writer::Known => "Last written by ",
            Writer::JustBefore => "Last written just before ",
            Writer::Outside => "Last changed from outside, found at ",
        }),
        Word::new(ev.name(place).unwrap_or_else(|| format!("{place:X}")), Tone::Name).to(Link::Address(place)),
    ])
}

/// What stands for an operand in front of its value.
pub(super) fn called(o: &Operand) -> &str {
    o.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&o.text)
}

/// The number of a general register, or of the one that it is a part of.
pub(super) fn register(name: &str) -> Option<u8> {
    let r = Register::values().find(|r| r.is_gpr() && format!("{r:?}").eq_ignore_ascii_case(name))?;
    Some(r.full_register().number() as u8)
}

pub(super) use remark::is_next;

/// What does not depend on the moment. What a register holds is known for the next instruction only.
pub(super) struct Fixed<'a>(pub(super) &'a Evidence<'a>);

impl Values for Fixed<'_> {
    fn register(&self, _: Register) -> Option<u64> {
        None
    }
    /// Without any flags a branch would have no operands. Which way it goes is not asked here.
    fn flags(&self) -> Option<u32> {
        Some(0)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.0.moment.map_or(0, |m| Values::read(m, va, out))
    }
}

/// The operands of an instruction, or of a call what it is given, as far as anyone knows what that is.
pub(super) fn slots(ev: &Evidence, i: &Insn) -> Vec<Operand> {
    if remark::decoded(ev, i).is_none() {
        return vec![];
    }
    let (code, ip) = (remark::bytes(ev, i), i.va.wrapping_add(ev.slide));
    let now = ev.moment.filter(|_| is_next(ev, i));
    let read = |with: &dyn Values| eval::read(&code, ip, ev.bits(), with, ev);
    let Some(r) = now.and_then(|m| read(m)).or_else(|| read(&Fixed(ev))) else { return vec![] };
    let args = if i.flow == Flow::Call { args(ev, i, r.goes, now.map(|m| m as &dyn Values)) } else { vec![] };
    // What is not written has nothing to say: a `push` names its place on the stack nowhere.
    let mut out: Vec<Operand> = if args.is_empty() { r.operands.into_iter().filter(|o| !o.span.is_empty()).collect() } else { args };
    // `test rax, rax` has one.
    out.dedup_by(|a, b| a.text == b.text);
    out.truncate(SLOTS);
    out
}

/// Names from the signature of what is called, or numbers for those that were the same kind of thing
/// each time.
fn args(ev: &Evidence, i: &Insn, goes: Goes, with: Option<&dyn Values>) -> Vec<Operand> {
    let to = if let Goes::Calls(to) = goes { to } else { None };
    let sig = to.and_then(|to| ev.sig(to)).or_else(|| ev.sig(i.target?.wrapping_add(ev.slide)));
    let seen = ev.code(i.va).map(|c| c.1);
    let arg = |n: usize, text: String, name| Operand {
        span: 0..0,
        text,
        name: Some(name),
        address: None,
        base: None,
        size: (ev.bits() / 8) as u8,
        value: with.and_then(|v| call::argument(n, sig.as_deref(), false, v, ev.bits())),
        write: false,
    };
    match &sig {
        Some(s) => s.params.iter().take(SLOTS).enumerate().map(|(n, p)| arg(n, format!("arg {}", n + 1), p.name.clone())).collect(),
        None => (0..SLOTS).filter_map(|n| Some(arg(n, remark::always(seen?.args[n], seen?.hits)?, format!("arg {}", n + 1)))).collect(),
    }
}

/// The function a call leads to and what it takes, where somebody has said so.
pub(super) fn signature(ev: &Evidence, i: &Insn) -> Option<Vec<Word>> {
    let to = i.target.filter(|_| i.flow == Flow::Call)?.wrapping_add(ev.slide);
    let s = ev.sig(to)?;
    let mut out = vec![Word::new(&s.name, Tone::Name).to(Link::Address(to)), quiet("(")];
    for (n, p) in s.params.iter().enumerate() {
        out.extend([quiet(if n == 0 { "" } else { ", " }), Word::new(&p.name, Tone::Plain)]);
    }
    out.push(quiet(")"));
    Some(out)
}

/// Whether there is anything to put on a card.
pub fn worth_it(doc: &Doc, at: u64) -> bool {
    !doc.know.marks.at(at).is_empty() || doc.know.notes.contains_key(&at) || doc.next == Some(at) || doc.changed(at) || doc.points.iter().any(|p| (p.at..p.at + p.watch.unwrap_or(1)).contains(&at))
}
