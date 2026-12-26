//! The parts of an instruction in the listing that can be clicked by themselves. In
//! `mov rcx, [rsp+modHandle]` these are `rcx`, `modHandle` and all of `[rsp+modHandle]`: the name leads
//! to what the variable holds, the brackets to where it lies, and either lights up wherever the function
//! uses it again.
use super::{
    card::Fixed,
    classes,
    doc::{Action, Doc},
    look::{Look, Phase},
    remark::{self, State},
    session,
    widgets::*,
};
use crate::{
    dbg::{Then, moment::Moment},
    re::{
        disasm::{Insn, Tok},
        eval::{self, Operand, Values},
        evidence::Evidence,
        flow::Want,
    },
};
use eframe::egui::Ui;
use iced_x86::Register;
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Register(Register),
    /// What stands in brackets by its name. The number says which brackets, from the left.
    Name(usize),
    /// The brackets with all that is in them.
    Place(usize),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    /// Characters of the text as it is shown.
    pub span: Range<usize>,
    pub kind: Kind,
    /// What it is called: a register, a variable or field, or what is in brackets without a name.
    pub name: String,
}

/// What lights up together.
#[derive(Clone, PartialEq, Debug)]
pub enum Same {
    Register(usize),
    Named(String),
}

impl Part {
    pub fn same(&self) -> Same {
        match self.kind {
            Kind::Register(r) => Same::Register(r.full_register().number()),
            _ => Same::Named(self.name.clone()),
        }
    }
}

static REGISTERS: LazyLock<HashMap<String, Register>> = LazyLock::new(|| Register::values().filter(|r| r.is_gpr()).map(|r| (format!("{r:?}").to_lowercase(), r)).collect());

/// Brackets come before what is in them, so that what is drawn later is on top.
pub fn of(tokens: &[(Tok, String)]) -> Arc<[Part]> {
    let (mut out, mut inner) = (vec![], vec![]);
    let (mut at, mut open, mut places) = (0, None::<usize>, 0);
    let mut called: Option<String> = None;
    let mut within = String::new();
    for (tok, s) in tokens {
        let n = s.chars().count();
        match tok {
            Tok::Register => {
                if let Some(r) = REGISTERS.get(&s.to_lowercase()) {
                    inner.push(Part { span: at..at + n, kind: Kind::Register(*r), name: s.clone() });
                }
            }
            Tok::Name if open.is_some() => {
                inner.push(Part { span: at..at + n, kind: Kind::Name(places), name: s.clone() });
                called = Some(s.clone());
            }
            _ => {}
        }
        if *tok != Tok::Text {
            within += s;
        } else {
            for (k, c) in s.chars().enumerate() {
                match c {
                    '[' => (open, called, within) = (Some(at + k), None, String::new()),
                    ']' => {
                        if let Some(from) = open.take() {
                            out.push(Part { span: from..at + k + 1, kind: Kind::Place(places), name: called.take().unwrap_or_else(|| format!("[{within}]")) });
                            places += 1;
                        }
                    }
                    c => within.push(c),
                }
            }
        }
        at += n;
    }
    out.extend(inner);
    out.into()
}

/// What a part is at the moment that is looked at.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub operand: Operand,
    /// Its type, if it is a variable on the stack that somebody has described.
    pub ty: Option<String>,
    /// The program is at this instruction. Of any other in the same function only what lies on the stack
    /// is known, and with the value it has now.
    pub next: bool,
    /// The program is there to be asked. Without it only a place that is always the same is known.
    pub now: bool,
    /// Address that it holds, if there is memory.
    pub holds: Option<u64>,
}

impl Found {
    /// Where a click leads.
    pub fn to(&self, kind: Kind) -> Option<u64> {
        match kind {
            Kind::Register(_) => self.holds,
            Kind::Name(_) => self.holds.or(self.operand.address),
            Kind::Place(_) => self.operand.address,
        }
    }
}

/// What a function leaves alone from its beginning to its end: where its frame is.
struct Settled<'a> {
    moment: &'a Moment,
    sp: Option<u64>,
    bp: Option<u64>,
}

impl Values for Settled<'_> {
    fn register(&self, r: Register) -> Option<u64> {
        let v = match r.full_register() {
            Register::RSP => self.sp,
            Register::RBP => self.bp,
            _ => None,
        }?;
        match r.size() {
            8 => Some(v),
            4 => Some(v as u32 as u64),
            _ => None,
        }
    }
    /// See `card::Fixed`.
    fn flags(&self) -> Option<u32> {
        Some(0)
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        Values::read(self.moment, va, out)
    }
}

impl State {
    /// `ev` looks at the call that is selected.
    pub(super) fn find(&mut self, ev: &Evidence, i: &Insn, part: &Part) -> Option<Found> {
        let moment = ev.moment;
        let next = moment.is_some_and(|m| m.frame == 0 && m.view.ip() == Some(i.va.wrapping_add(ev.slide)));
        let entry = moment.and_then(|m| self.entry(ev, m, i.va));
        let there = |v: u64| v >= 0x1_0000 && moment.is_some_and(|m| Values::read(m, v, &mut [0]) == 1);
        let held = |v: Option<u64>, size: usize| v.filter(|v| size as u32 * 8 == ev.bits() && there(*v));
        if let Kind::Register(r) = part.kind {
            let value = moment.filter(|_| next).and_then(|m| Values::register(m, r))?;
            let operand = Operand { span: 0..0, text: part.name.clone(), name: None, address: None, base: None, size: r.size() as u8, value: Some(value), write: false };
            return Some(Found { operand, ty: None, next, now: true, holds: held(Some(value), r.size()) });
        }
        let (code, ip) = (remark::bytes(ev, i), i.va.wrapping_add(ev.slide));
        let read = match (moment, entry) {
            (Some(m), _) if next => eval::read(&code, ip, ev.bits(), m, ev),
            (Some(moment), Some((function, entry))) => {
                let [sp, bp] = self.pointers(ev, function, i.va).map(|by| by.map(|by| entry.wrapping_add_signed(by as i64)));
                eval::read(&code, ip, ev.bits(), &Settled { moment, sp, bp }, ev)
            }
            // What no register has a part in, as in `call [CreateFileW]`, is the same everywhere and always.
            _ => eval::read(&code, ip, ev.bits(), &Fixed(ev), ev),
        };
        let (Kind::Name(nth) | Kind::Place(nth)) = part.kind else { return None };
        let mut operand = read?.operands.into_iter().filter(|o| o.text.ends_with(']')).nth(nth).filter(|o| o.address.is_some())?;
        if !part.name.starts_with('[') {
            operand.name = Some(part.name.clone());
        }
        let ty = entry.and_then(|(function, entry)| {
            let by = operand.address?.wrapping_sub(entry) as i64;
            ev.slot(function, i32::try_from(by).ok()?).map(|s| s.1)
        });
        // `lea` has no size, and what it gives is the address itself.
        let holds = held(operand.value, operand.size as usize);
        Some(Found { now: moment.is_some(), operand, ty: ty.filter(|t| !t.is_empty()), next, holds })
    }

    /// The function around an address, and the stack pointer it began with, if the selected call is in it.
    fn entry(&mut self, ev: &Evidence, m: &Moment, va: u64) -> Option<(u64, u64)> {
        let image = ev.image?;
        // Whoever has called something is inside that call, not at what comes after it.
        let ip = Values::register(m, if ev.bits() == 64 { Register::RIP } else { Register::EIP })?.wrapping_sub(ev.slide).wrapping_sub((m.frame > 0) as u64);
        let function = remark::began(image, ip).filter(|f| remark::began(image, va) == Some(*f))?;
        let [sp, bp] = self.pointers(ev, function, ip);
        let from = |r32, r64, by: Option<i32>| Some(Values::register(m, if ev.bits() == 64 { r64 } else { r32 })?.wrapping_sub(by? as i64 as u64));
        let entry = from(Register::ESP, Register::RSP, sp).or_else(|| from(Register::EBP, Register::RBP, bp))?;
        Some((function, entry & (u64::MAX >> (64 - ev.bits()))))
    }
}

/// Where Enter leads on an instruction that names no target: to what its memory holds, or there.
pub(super) fn enter(look: &Look, doc: &mut Doc) -> Option<u64> {
    let i = doc.in_code().then(|| doc.insn_at(doc.focus().start)).flatten()?;
    let mut rows = std::mem::take(&mut doc.rows);
    let ev = look.on(doc);
    let next = remark::is_next(&ev, &i);
    let parts = rows.row(&ev, &i, next).parts.clone();
    // A name says more than the brackets around it, and a register is what is left.
    let order = |p: &&Part| match p.kind {
        Kind::Name(_) => 0,
        Kind::Place(_) => 1,
        Kind::Register(_) => 2,
    };
    let mut all: Vec<&Part> = parts.iter().collect();
    all.sort_by_key(order);
    let to = all.into_iter().find_map(|p| {
        let f = rows.find(&ev, &i, p)?;
        f.holds.or(f.to(p.kind))
    });
    doc.rows = rows;
    to
}

/// What can be done with a part, above what can be done with its instruction.
#[expect(clippy::too_many_arguments)]
pub(super) fn menu(ui: &mut Ui, look: &Look, doc: &Doc, part: &Part, f: &Found, go: &dyn Fn(u64) -> Action, actions: &mut Vec<Action>, instruction: impl FnOnce(&mut Ui, &mut Vec<Action>)) {
    ui.set_width(270.0);
    let o = &f.operand;
    let name = if matches!(part.kind, Kind::Register(_)) { &part.name } else { o.name.as_ref().unwrap_or(&part.name) };
    let name = if name.chars().count() > 20 { "it" } else { name };
    if let Some(to) = f.holds
        && menu_item(ui, ph::ARROW_ELBOW_DOWN_RIGHT, &format!("Go to what {name} holds"), "")
    {
        actions.push(go(to));
    }
    if let Some(va) = f.holds {
        classes::offer(ui, look, Some(doc), classes::To { va, stored: o.address.filter(|_| !matches!(part.kind, Kind::Register(_))), ..Default::default() }, actions);
    }
    if let Some(at) = o.address
        && menu_item(ui, ph::CROSSHAIR, &format!("Go to where {name} is"), "")
    {
        actions.push(go(at));
    }
    let want = match (part.kind, o.address) {
        (Kind::Register(r), _) => Some(Want::Register(r.full_register().number() as u8)),
        (_, Some(at)) if o.size > 0 => Some(Want::Memory(at..at + o.size as u64)),
        _ => None,
    };
    if let Some(want) = want.filter(|_| f.now)
        && menu_item(ui, ph::ARROW_BEND_UP_LEFT, "Where this came from", "")
    {
        actions.push(Action::WhereFrom(want));
    }
    if let (Some(at), Some(view), Phase::Stopped) = (o.address.filter(|_| f.now && o.size > 0), look.now, look.phase)
        && menu_item(ui, ph::PENCIL_SIMPLE_LINE, "Stop when it is written", "")
    {
        actions.push(Action::Stop { places: vec![(view.place(at), session::watch(true, at, o.size as u64))], then: Then::Stop });
    }
    for (v, label, done) in [(o.value, "Copy value", "Value copied"), (o.address, "Copy address", "Address copied")] {
        if let Some(v) = v
            && menu_item(ui, ph::COPY, label, "")
        {
            actions.push(Action::CopyText(format!("{v:X}"), done));
        }
    }
    ui.add_space(3.0);
    hline(ui);
    ui.add_space(3.0);
    submenu(ui, ph::CODE, "Instruction", |ui| instruction(ui, actions));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(t: &[(Tok, &str)]) -> Vec<(Tok, String)> {
        t.iter().map(|t| (t.0, t.1.to_string())).collect()
    }

    #[test]
    fn a_line_falls_into_its_parts() {
        use Tok::*;
        let t = tokens(&[(Mnemonic, "mov"), (Text, " "), (Register, "rcx"), (Text, ", ["), (Register, "rsp"), (Text, "+"), (Name, "modHandle"), (Text, "]")]);
        let all: String = t.iter().map(|t| t.1.as_str()).collect();
        let parts = of(&t);
        let shown: Vec<_> = parts.iter().map(|p| (&all[p.span.clone()], p.name.as_str(), p.same())).collect();
        assert_eq!(shown, [
            ("[rsp+modHandle]", "modHandle", Same::Named("modHandle".into())),
            ("rcx", "rcx", Same::Register(1)),
            ("rsp", "rsp", Same::Register(4)),
            ("modHandle", "modHandle", Same::Named("modHandle".into())),
        ]);
    }

    #[test]
    fn parts_of_a_register_are_the_register() {
        use Tok::*;
        let of = |r| super::of(&tokens(&[(Register, r)]))[0].same();
        assert_eq!([of("eax"), of("AL"), of("ah")], [of("rax"), of("rax"), of("rax")]);
        assert_ne!(of("ecx"), of("rax"));
        // Nothing is known about the others, and a name outside of brackets is a target.
        assert!(super::of(&tokens(&[(Register, "xmm0"), (Text, " → "), (Name, "load")])).is_empty());
    }

    #[test]
    fn brackets_without_a_name_are_called_by_what_is_in_them() {
        use Tok::*;
        let t = tokens(&[(Mnemonic, "movsd"), (Text, " ["), (Register, "rdi"), (Text, "], ["), (Register, "rsi"), (Text, "+"), (Number, "0x24"), (Text, "]")]);
        let names: Vec<_> = of(&t).iter().filter(|p| matches!(p.kind, Kind::Place(_))).map(|p| (p.name.clone(), p.kind)).collect();
        assert_eq!(names, [("[rdi]".into(), Kind::Place(0)), ("[rsi+0x24]".into(), Kind::Place(1))]);
    }
}
