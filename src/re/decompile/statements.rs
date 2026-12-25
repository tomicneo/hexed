//! Which code stands behind which line of the text, for breakpoints, steps and the arrow.
use super::{Context, Cpu, Kind, Means, Pseudo};
use iced_x86::{CodeSize, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use std::{collections::BTreeMap, ops::Range};

/// Lines count from 1. A statement that is broken over several is known by its first.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Statements {
    /// Sorted, neighbours of the same line put together.
    runs: Vec<(Range<u64>, u32)>,
    /// The first line of the statement that each line is a part of.
    first: Vec<u32>,
}

pub(super) struct Insn {
    pub va: u64,
    pub end: u64,
    /// What follows it is not what runs after it.
    pub ends: bool,
    /// Only makes room, or puts away what came in registers.
    prologue: bool,
    /// On x86 and x64.
    pub code: Option<Instruction>,
}

impl Statements {
    /// The function begins at `function` and `end` is behind it at the latest.
    pub fn new(p: &Pseudo, function: u64, end: u64, code: &dyn Context) -> Self {
        let first = statements(&p.text);
        let of = |line: u32| first.get(line as usize - 1).copied().unwrap_or(line);
        let marked: BTreeMap<u64, u32> = p.lines().into_iter().filter_map(|(va, l)| Some((va, of(l.first()? + 1)))).collect();
        let head = p.marks.iter().find(|m| m.kind == Kind::Function && m.means == Means::Function(function)).map_or(1, |m| of(1 + p.text[..m.range.start as usize].matches('\n').count() as u32));
        let insns = decode(function, end, &marked, code);
        let mut lines: Vec<Option<u32>> = vec![None; insns.len()];
        // What a statement needs is made ready before it, so that belongs to the statement behind it.
        let mut next = None;
        for (i, insn) in insns.iter().enumerate().rev() {
            next = marked.get(&insn.va).copied().or(next.filter(|_| !insn.ends));
            lines[i] = next;
        }
        for (i, line) in kept(&insns, &marked) {
            lines[i] = Some(line);
        }
        for (line, _) in lines.iter_mut().zip(&insns).take_while(|(_, i)| i.prologue) {
            *line = Some(head);
        }
        let mut runs: Vec<(Range<u64>, u32)> = vec![];
        let mut last = head;
        for (insn, line) in insns.iter().zip(lines) {
            last = line.unwrap_or(last);
            match runs.last_mut() {
                Some((r, l)) if *l == last && r.end == insn.va => r.end = insn.end,
                _ => runs.push((insn.va..insn.end, last)),
            }
        }
        Self { runs, first }
    }

    /// The line of an instruction.
    pub fn line(&self, va: u64) -> Option<u32> {
        let (r, line) = self.runs.get(self.runs.partition_point(|r| r.0.start <= va).checked_sub(1)?)?;
        r.contains(&va).then_some(*line)
    }

    /// The code of the statement that a line is a part of.
    pub fn code(&self, line: u32) -> impl Iterator<Item = Range<u64>> {
        let first = self.first.get(line.wrapping_sub(1) as usize).copied().unwrap_or(line);
        self.runs.iter().filter(move |r| r.1 == first).map(|r| r.0.clone())
    }

    /// Where a breakpoint on the statement of a line goes.
    pub fn entry(&self, line: u32) -> Option<u64> {
        self.code(line).map(|r| r.start).next()
    }

    /// The statement at a line or the next one with code.
    pub fn next(&self, line: u32) -> Option<u32> {
        let first = *self.first.get(line.wrapping_sub(1) as usize)?;
        self.runs.iter().map(|r| r.1).filter(|l| *l >= first).min()
    }

    /// All lines of the statement at a line.
    pub fn whole(&self, line: u32) -> Range<u32> {
        let first = self.first.get(line.wrapping_sub(1) as usize).copied().unwrap_or(line);
        let n = self.first.iter().skip(first as usize - 1).take_while(|f| **f == first).count() as u32;
        first..first + n.max(1)
    }

    pub fn contains(&self, va: u64) -> bool {
        self.runs.iter().any(|r| r.0.contains(&va))
    }
}

/// For every line the one that its statement begins at. A long one goes on in the lines below it.
fn statements(text: &str) -> Vec<u32> {
    let mut out: Vec<u32> = vec![];
    let mut open = false;
    let mut comment = false;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        open &= !line.is_empty();
        out.push(if open { out[i - 1] } else { i as u32 + 1 });
        comment = if line.starts_with("/*") || comment { !line.ends_with("*/") } else { false };
        let done = line.is_empty() || line.ends_with([';', '{', '}', ':']) || line.ends_with("*/") || comment;
        open = !done;
    }
    out
}

/// Instructions one after the other, taken up again wherever the text knows of one.
pub(super) fn decode(function: u64, end: u64, marked: &BTreeMap<u64, u32>, code: &dyn Context) -> Vec<Insn> {
    let Some(cpu) = code.layout().cpu else { return vec![] };
    let mut out = vec![];
    let size = match cpu {
        Cpu::X86 | Cpu::X64 => 0,
        Cpu::Thumb => 2,
        Cpu::Arm | Cpu::Arm64 => 4,
    };
    let begin = marked.keys().next().map_or(function, |m| function.min(*m));
    let last = marked.keys().next_back().copied().unwrap_or(function);
    if size > 0 {
        let to = (last + size).min(begin + (1 << 20));
        return (begin..to).step_by(size as usize).map(|va| Insn { va, end: va + size, ends: false, prologue: false, code: None }).collect();
    }
    let mut at = begin;
    while at < end.max(last + 1) {
        let mut bytes = [0; 4096];
        let n = code.bytes(at, &mut bytes);
        let mut decoder = Decoder::with_ip(if cpu == Cpu::X64 { 64 } else { 32 }, &bytes[..n], at, DecoderOptions::NONE);
        let from = at;
        while decoder.can_decode() {
            // The rest of the last one may be in the next part.
            if n == bytes.len() && decoder.position() + 15 > n {
                break;
            }
            let i = decoder.decode();
            let next = marked.range(i.ip() + 1..).next().map(|m| *m.0);
            if i.is_invalid() || next.is_some_and(|m| m < i.next_ip()) {
                // Data between the code.
                match next {
                    Some(m) => at = m,
                    None => return out,
                }
                break;
            }
            let ends = matches!(i.flow_control(), FlowControl::Return | FlowControl::UnconditionalBranch | FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception);
            out.push(Insn { va: i.ip(), end: i.next_ip(), ends, prologue: prologue(&i), code: Some(i) });
            at = i.next_ip();
            if ends && !marked.contains_key(&at) {
                match next {
                    Some(m) if m > at => at = m,
                    Some(_) => {}
                    None => return out,
                }
                break;
            }
        }
        if at == from {
            break;
        }
    }
    out
}

/// Instructions behind those that a line is known by, which still belong to it: they put what it has
/// worked out where the variable is, or take from the stack what a call was given. Before them the
/// variable has its old value.
fn kept(insns: &[Insn], marked: &BTreeMap<u64, u32>) -> Vec<(usize, u32)> {
    let mut out = vec![];
    let mut held: Vec<Register> = vec![];
    let (mut line, mut moves, mut called) = (None, vec![], false);
    for (n, insn) in insns.iter().enumerate() {
        let Some(i) = &insn.code else { break };
        let (to, from) = (i.op0_register().full_register(), i.op1_register().full_register());
        let copies = matches!(i.mnemonic(), Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx | Mnemonic::Movsxd | Mnemonic::Movss | Mnemonic::Movsd | Mnemonic::Movaps | Mnemonic::Movups | Mnemonic::Movd | Mnemonic::Movq);
        let pops = matches!(i.mnemonic(), Mnemonic::Fstp | Mnemonic::Fst | Mnemonic::Fistp);
        if let Some(l) = marked.get(&insn.va) {
            called = matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall);
            line = Some(*l).filter(|_| !insn.ends);
            moves.clear();
            held = if called { vec![Register::RAX, Register::XMM0.full_register(), Register::ST0] } else { vec![to, Register::ST0] };
            held.retain(|r| *r != Register::None);
            continue;
        }
        let Some(l) = line else { continue };
        let clean = called && (i.mnemonic() == Mnemonic::Add && to == Register::RSP && i.op1_kind() != OpKind::Register || i.mnemonic() == Mnemonic::Pop && to == Register::RCX && i.code_size() == CodeSize::Code32);
        let stores = i.op0_kind() == OpKind::Memory && (copies && held.contains(&from) || pops && held.contains(&Register::ST0));
        if clean || stores {
            out.extend(moves.drain(..).chain([n]).map(|n| (n, l)));
            held.retain(|r| !pops || *r != Register::ST0);
        } else if copies && held.contains(&from) && to != Register::None {
            moves.push(n);
            held.push(to);
        } else {
            line = None;
        }
    }
    out
}

fn prologue(i: &Instruction) -> bool {
    let sp = |r: Register| matches!(r.full_register(), Register::RSP | Register::RBP);
    match i.mnemonic() {
        Mnemonic::Push => i.op0_kind() == OpKind::Register,
        Mnemonic::Sub => i.op0_kind() == OpKind::Register && i.op0_register().full_register() == Register::RSP,
        Mnemonic::Lea => i.op0_register().full_register() == Register::RBP && sp(i.memory_base()),
        Mnemonic::Mov if i.op0_kind() == OpKind::Memory => i.op1_kind() == OpKind::Register && matches!(i.memory_base().full_register(), Register::RSP | Register::R11) && i.memory_index() == Register::None,
        Mnemonic::Mov => i.op1_kind() == OpKind::Register && i.op1_register().full_register() == Register::RSP,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_over_several_lines_is_one() {
        let text = "/* From here\n   on */\nint f(int a,\n    int b)\n\n{\n    int b;\n    b = a +\n        1;\n    if (b) {\n        return\n            2;\n    }\n}\n";
        assert_eq!(statements(text), [1, 2, 3, 3, 5, 6, 7, 8, 8, 10, 11, 11, 13, 14]);
    }
}
