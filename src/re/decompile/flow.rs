//! Where the program keeps a variable of the text at an instruction, as far as that is certain. A register
//! holds many things one after the other, so it counts only where nothing else can be in it.
use super::{Context, Cpu, Kind, Means, Pseudo, Storage, statements::decode};
use iced_x86::{FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};
use std::{collections::{BTreeMap, HashMap}, ops::Range};

/// Variables beyond this many of one function are not followed.
const MANY: usize = 600;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kept {
    Register(Register),
    /// From the stack pointer at the function's entry.
    Stack(i32),
    /// An address.
    Memory(u64),
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Flow {
    /// For each variable in a register how the text calls that one, and which hold it where, in order.
    held: HashMap<u32, (Register, Vec<(Range<u64>, u32)>)>,
    /// Parameters that were put away where the function begins and are never written again: the slot, and
    /// from where on they are in it.
    spilled: HashMap<u32, (i32, u64)>,
    /// A jump that nobody can follow. Code after it may come from anywhere.
    lost: bool,
}

const ELSEWHERE: &str = "It is in a register that may hold something else at this instruction";

impl Flow {
    /// The function begins at `function` and `end` is behind it at the latest.
    pub fn new(p: &Pseudo, function: u64, end: u64, code: &dyn Context) -> Self {
        let mut out = Self::default();
        let Some(cpu @ (Cpu::X86 | Cpu::X64)) = code.layout().cpu else { return out };
        let mut marked: BTreeMap<u64, u32> = p.marks.iter().filter_map(|m| Some((m.at?, 0))).collect();
        let read = |marked: &BTreeMap<u64, u32>| -> Vec<(u64, bool, Instruction)> { decode(function, end, marked, code).into_iter().filter_map(|i| Some((i.va, i.ends, i.code?))).collect() };
        let mut insns = read(&marked);
        // The text says nothing of code that only gets a call ready, but where a branch leads there is some. Behind it
        // there can be more of those.
        for _ in 0..16 {
            let jumps = insns.iter().filter(|i| matches!(i.2.flow_control(), FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch)).map(|i| i.2.near_branch_target());
            let inside = |va: &u64| (function..end).contains(va) && match insns.partition_point(|i| i.0 <= *va) {
                0 => true,
                // Not into the middle of one.
                n => insns[n - 1].2.next_ip() <= *va,
            };
            let new: Vec<u64> = jumps.filter(inside).collect();
            if new.is_empty() {
                break;
            }
            marked.extend(new.into_iter().map(|va| (va, 0)));
            insns = read(&marked);
        }
        let nth = |va: u64| insns.binary_search_by_key(&va, |i| i.0).ok();
        let Some(entry) = nth(function) else { return out };
        // From each instruction to those that can follow it.
        let mut before: Vec<Vec<u32>> = vec![vec![]; insns.len()];
        for (i, (_, ends, insn)) in insns.iter().enumerate() {
            if !ends && insns.get(i + 1).is_some_and(|n| n.0 == insn.next_ip()) {
                before[i + 1].push(i as u32);
            }
            match insn.flow_control() {
                FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                    if let Some(to) = nth(insn.near_branch_target()) {
                        before[to].push(i as u32);
                    }
                }
                // Through the import table it leaves the function.
                FlowControl::IndirectBranch if !insn.is_ip_rel_memory_operand() => out.lost = true,
                _ => {}
            }
        }
        let mut info = InstructionInfoFactory::new();
        let writes: Vec<u32> = insns.iter().map(|i| written(&mut info, &i.2, cpu)).collect();
        let sets = sets(p);
        for (n, v) in p.variables.iter().enumerate().take(MANY) {
            let Some((name, from)) = (match &v.storage { Some(Storage::Register(name, from)) => Some((name, *from)), _ => None }) else { continue };
            let Some(r) = register(name) else { continue };
            let n = n as u32;
            let set = sets.get(&n).map_or(&[][..], |s| s);
            let Some(set) = set.iter().map(|va| nth(*va)).collect::<Option<Vec<usize>>>() else { continue };
            if from == 0 && set.is_empty() && cpu == Cpu::X64 {
                out.spilled.extend(spilled(&insns, entry, r).map(|s| (n, s)));
            }
            if !out.lost {
                let own = 1 << r.full_register().number();
                let after = |i: usize, was: u32| {
                    let (va, _, insn) = &insns[i];
                    let kept = was & !writes[i];
                    if set.contains(&i) {
                        // Wherever its value was before, that is the old one.
                        made_in(insn, r, writes[i])
                    } else if *va == from && writes[i] & own != 0 {
                        own
                    } else {
                        kept | copied(insn, r, was)
                    }
                };
                out.held.insert(n, (r, held(&insns, &before, entry, if from == 0 { own } else { 0 }, after)));
            }
        }
        out
    }

    /// The slot that holds a parameter for as long as the function runs, once its beginning is over.
    pub fn put_away(&self, var: u32) -> Option<i32> {
        self.spilled.get(&var).map(|s| s.0)
    }

    /// Where the value of a variable is before the instruction at `va` runs, or why nobody can say.
    pub fn kept(&self, p: &Pseudo, var: u32, va: u64) -> Result<Kept, &'static str> {
        match &p.variables.get(var as usize).ok_or("It is not known here")?.storage {
            Some(Storage::Stack(at)) => return Ok(Kept::Stack(*at)),
            Some(Storage::Memory(at)) => return Ok(Kept::Memory(*at)),
            Some(Storage::Passing(..)) => return Err("It is a step on the way, which the program keeps nowhere"),
            None => return Err("It is kept in several places"),
            Some(Storage::Register(..)) => {}
        }
        if let Some((r, all)) = self.held.get(&var)
            && let Some((_, all)) = all.get(all.partition_point(|h| h.0.end <= va)).filter(|h| h.0.contains(&va))
            && let Some(r) = one_of(*all, *r)
        {
            return Ok(Kept::Register(r));
        }
        if let Some((slot, _)) = self.spilled.get(&var).filter(|s| va >= s.1) {
            return Ok(Kept::Stack(*slot));
        }
        Err(if self.lost { "The function jumps through a table, so nobody can say what its registers hold" } else { ELSEWHERE })
    }
}

/// Which registers hold the variable on every way, one bit for each. `first` do where the function begins, and
/// `after` says of an instruction which ones do behind it, by those that did before.
fn held(insns: &[(u64, bool, Instruction)], before: &[Vec<u32>], entry: usize, first: u32, after: impl Fn(usize, u32) -> u32) -> Vec<(Range<u64>, u32)> {
    // Taken for all of them until something speaks against it. Where no way leads that is known, such as to what
    // handles an exception, nobody knows what they hold, up to where the variable is set again.
    let mut all: Vec<u32> = before.iter().map(|b| if b.is_empty() { u32::MAX } else { 0 }).collect();
    all[entry] = u32::MAX;
    while (0..insns.len()).fold(false, |new, i| {
        let leads = all[i] == 0 && before[i].iter().any(|b| all[*b as usize] != 0);
        if leads {
            all[i] = u32::MAX;
        }
        new | leads
    }) {}
    loop {
        let mut changed = false;
        for i in 0..insns.len() {
            let begins = if i == entry { first } else if before[i].is_empty() { 0 } else { u32::MAX };
            let new = all[i] & before[i].iter().fold(begins, |a, b| a & after(*b as usize, all[*b as usize]));
            if all[i] != new {
                (all[i], changed) = (new, true);
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: Vec<(Range<u64>, u32)> = vec![];
    for (i, all) in insns.iter().zip(all).filter(|i| i.1 != 0) {
        match out.last_mut() {
            Some((r, of)) if r.end == i.0 && *of == all => r.end = i.2.next_ip(),
            _ => out.push((i.0..i.2.next_ip(), all)),
        }
    }
    out
}

/// One of the registers in `all`, as large as `r`, which is the first choice.
fn one_of(all: u32, r: Register) -> Option<Register> {
    if all & 1 << r.full_register().number() != 0 {
        return Some(r);
    }
    Register::values().find(|o| o.is_gpr() && o.size() == r.size() && !high(*o) && all & 1 << o.full_register().number() != 0)
}

fn high(r: Register) -> bool {
    matches!(r, Register::AH | Register::BH | Register::CH | Register::DH)
}

/// The register in which an instruction leaves the new value of a variable that the text keeps in `r`, if there is no
/// doubt about it. `writes` is all that it changes.
fn made_in(i: &Instruction, r: Register, writes: u32) -> u32 {
    if matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) {
        // The others that it changes hold nothing that anybody knows.
        return 1;
    }
    let own = 1 << r.full_register().number();
    if writes & own != 0 {
        return own;
    }
    if i.op_count() == 0 || i.op0_kind() != OpKind::Register {
        return 0;
    }
    let to = i.op0_register();
    // Of the size of a byte it may also be what a comparison found, which is in no register.
    let sure = to.is_gpr() && r.size() > 1 && to.size() == r.size() && writes == 1 << to.full_register().number();
    if sure { writes } else { 0 }
}

/// The register that an instruction copies the variable to, if it takes it from one of those in `all`.
fn copied(i: &Instruction, r: Register, all: u32) -> u32 {
    let plain = i.op_count() == 2 && i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Register && matches!(i.mnemonic(), Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx | Mnemonic::Movsxd);
    if !plain {
        return 0;
    }
    let ends = [i.op0_register(), i.op1_register()];
    let whole = ends.iter().all(|e| e.is_gpr() && !high(*e) && e.size() >= r.size());
    let [to, from] = ends.map(|e| 1 << e.full_register().number());
    if whole && all & from != 0 { to } else { 0 }
}

/// The general registers that an instruction may change, one bit for each.
fn written(info: &mut InstructionInfoFactory, i: &Instruction, cpu: Cpu) -> u32 {
    let mut out = 0;
    for r in info.info(i).used_registers() {
        let full = r.register().full_register();
        if full.is_gpr() && !matches!(r.access(), OpAccess::None | OpAccess::Read | OpAccess::CondRead | OpAccess::NoMemAccess) {
            out |= 1 << full.number();
        }
    }
    if matches!(i.flow_control(), FlowControl::Call | FlowControl::IndirectCall) {
        // What a function may leave behind as it likes: a, c and d, and r8 to r11.
        out |= if cpu == Cpu::X64 { 0xF07 } else { 0x7 };
    }
    out
}

/// The instructions that set each variable in the text, by its number.
fn sets(p: &Pseudo) -> HashMap<u32, Vec<u64>> {
    let word = |n: usize| p.marks.get(n).map_or("", |m| &p.text[m.range.start as usize..m.range.end as usize]);
    let mut out: HashMap<u32, Vec<u64>> = HashMap::new();
    for (n, m) in p.marks.iter().enumerate() {
        let (Means::Variable(v), Kind::Variable | Kind::Parameter) = (&m.means, m.kind) else { continue };
        let next = word(n + 1);
        let set = next.ends_with('=') && !matches!(next, "==" | "!=" | "<=" | ">=") || matches!(next, "++" | "--");
        if set && !matches!(n.checked_sub(1).map_or("", word), "*" | "." | "->" | "&") {
            out.entry(*v).or_default().push(m.at.unwrap_or(0));
        }
    }
    out
}

/// Where a function that begins at `entry` puts the parameter in `r`, if nothing else is ever put there.
fn spilled(insns: &[(u64, bool, Instruction)], entry: usize, r: Register) -> Option<(i32, u64)> {
    let by = |i: &Instruction| i32::try_from(i.memory_displacement64() as i64).ok();
    let plain = |i: &Instruction| i.memory_base() == Register::RSP && i.memory_index() == Register::None;
    // `frame` is where the frame pointer is, if this function sets it.
    let (mut sp, mut frame, mut found, mut body) = (0, None, None, None);
    for (_, _, i) in &insns[entry..] {
        match i.mnemonic() {
            Mnemonic::Push => sp -= 8,
            Mnemonic::Sub if i.op0_kind() == OpKind::Register && i.op0_register() == Register::RSP => sp -= i32::try_from(i.immediate(1)).ok()?,
            Mnemonic::Mov if i.op0_kind() == OpKind::Memory && i.op1_kind() == OpKind::Register && plain(i) => {
                if found.is_none() && i.op1_register().full_register() == r.full_register() && i.op1_register().size() >= r.size() {
                    found = Some((sp + by(i)?, i.next_ip()));
                }
            }
            Mnemonic::Mov if i.op0_kind() == OpKind::Register && i.op0_register() == Register::RBP && i.op1_register() == Register::RSP => frame = Some(sp),
            Mnemonic::Lea if i.op0_register() == Register::RBP && plain(i) => frame = Some(sp + by(i)?),
            _ => {
                body = Some((sp, i.ip()));
                break;
            }
        }
    }
    let ((slot, from), (sp, body)) = (found?, body?);
    // Written again, or given to somebody who may write it.
    let again = |i: &Instruction| {
        let base = match i.memory_base() {
            Register::RSP => Some(sp),
            Register::RBP => frame,
            _ => None,
        };
        let near = base.is_some_and(|base| by(i).is_none_or(|n| (slot..slot + 8).contains(&(base + n)) || i.memory_index() != Register::None && base + n <= slot));
        near && (i.mnemonic() == Mnemonic::Lea || i.op0_kind() == OpKind::Memory && !matches!(i.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push))
    };
    (!insns.iter().filter(|i| i.0 >= body || i.0 < insns[entry].0).any(|i| again(&i.2))).then_some((slot, from))
}

/// `R8B` and the like are called otherwise by iced.
fn register(name: &str) -> Option<Register> {
    let name = name.strip_suffix('B').filter(|n| n.starts_with('R') && n[1..].parse::<u8>().is_ok()).map_or_else(|| name.to_string(), |n| format!("{n}L"));
    Register::values().find(|r| r.is_gpr() && format!("{r:?}") == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_have_the_names_of_ghidra() {
        assert_eq!(["RAX", "ECX", "R8B", "R9D", "DIL", "XMM0_Qa"].map(register), [Some(Register::RAX), Some(Register::ECX), Some(Register::R8L), Some(Register::R9D), Some(Register::DIL), None]);
    }
}
