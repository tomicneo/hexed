//! What one instruction does with the values at hand, in words and in numbers.
//! `ui/dock.rs`, `ui/card.rs` and `dbg/story.rs` call it through `Evidence`.
use super::{
    call::{self, Form, Sig},
    disasm::formatter,
    phrase::{Link, Tone, WHOLE, Word},
};
use crate::dbg::moment;
use iced_x86::{
    ConditionCode, Decoder, DecoderOptions, FlowControl, Formatter, Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess, OpKind, Register, SymbolResolver, SymbolResult,
};
use std::{ops::Range, sync::Arc};

/// Where values come from: a `Moment`, or a recorded step.
pub trait Values {
    fn register(&self, r: iced_x86::Register) -> Option<u64>;
    /// The flags register, which decides conditional branches. iced has no name for it.
    fn flags(&self) -> Option<u32>;
    fn read(&self, va: u64, out: &mut [u8]) -> usize;
    /// Whether it is certain that no memory is there, which is more than that nobody can read it.
    fn missing(&self, _va: u64) -> bool {
        false
    }
}

/// Where names come from: `Evidence`. Addresses are those of the program, as in `Values`.
pub trait Naming {
    fn name(&self, va: u64) -> Option<String>;
    /// The field that `[base+disp]` reaches at `ip`, such as `Player.health`.
    fn field(&self, ip: u64, base: u8, disp: i64) -> Option<String>;
    fn sig(&self, va: u64) -> Option<Arc<Sig>>;
}

#[derive(Clone, PartialEq, Debug)]
pub struct Reading {
    /// What will happen, such as "will jump, because [rbx+18] is 0".
    pub sentence: Vec<Word>,
    pub operands: Vec<Operand>,
    pub goes: Goes,
    /// Address and size. Larger than 128 bytes comes in pieces; of a repeated instruction it is the
    /// first round.
    pub reads: Vec<(u64, u8)>,
    pub writes: Vec<(u64, u8)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Operand {
    /// Where it stands in the instruction's text, as the listing writes it. Empty for what is not
    /// written there, such as the arguments of a call.
    pub span: Range<usize>,
    pub text: String,
    /// What it is called here, such as a parameter or a field.
    pub name: Option<String>,
    pub address: Option<u64>,
    /// Register and displacement the address was made from, if there is nothing else in it.
    pub base: Option<(u8, i64)>,
    pub size: u8,
    /// What is there before the instruction runs. `None` too for more than 8 bytes.
    pub value: Option<u64>,
    pub write: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Goes {
    #[default]
    On,
    Jumps { to: Option<u64> },
    /// A conditional branch that is not taken.
    Falls,
    Calls(Option<u64>),
    Returns(Option<u64>),
}

/// Names that stand in the instruction's text in place of numbers.
struct Names(Vec<(u64, String)>);

impl SymbolResolver for Names {
    fn symbol(&mut self, _: &Instruction, _: u32, _: Option<u32>, address: u64, _: u32) -> Option<SymbolResult<'_>> {
        self.0.iter().find(|n| n.0 == address).map(|n| SymbolResult::with_str(address, &n.1))
    }
}

/// Read the instruction at the start of `code`. `None` if it is not one, or if it is a conditional
/// branch and nobody knows what decides it.
pub fn read(code: &[u8], ip: u64, bits: u32, with: &dyn Values, know: &dyn Naming) -> Option<Reading> {
    if !matches!(bits, 32 | 64) {
        return None;
    }
    let i = Decoder::with_ip(bits, code, ip, DecoderOptions::NONE).decode();
    if i.is_invalid() {
        return None;
    }
    let mut factory = InstructionInfoFactory::new();
    let info = factory.info(&i);

    let (mut reads, mut writes, mut surely) = (vec![], vec![], vec![]);
    let runs = !i.is_string_instruction() || !(i.has_rep_prefix() || i.has_repne_prefix()) || with.register(counter(&i)) != Some(0);
    for m in info.used_memory().iter().filter(|_| runs) {
        // The length of a repeated one is left open.
        let size = if m.memory_size() == MemorySize::Unknown { i.memory_size() } else { m.memory_size() }.size();
        let at = if finds_bit(&i) { address(&i, 0, with) } else { m.virtual_address(0, |r, _, vector| if vector == 0 { place(r, with) } else { None }) };
        let Some(at) = at else { continue };
        let pieces = (0..size).step_by(128).map(|n| (at.wrapping_add(n as u64), (size - n).min(128) as u8));
        if !matches!(m.access(), OpAccess::CondRead | OpAccess::CondWrite) {
            surely.push(at);
        }
        if reading(m.access()) {
            reads.extend(pieces.clone());
        }
        if writing(m.access()) {
            writes.extend(pieces);
        }
    }

    let pointer = |at: u64, size: usize| word(with, at, size);
    let mut operands: Vec<Operand> = (0..i.op_count()).map(|k| operand(&i, k, bits, with, know, &pointer, writing(info.op_access(k)))).collect();

    let target = || match i.op_kind(0) {
        OpKind::FarBranch16 => Some(i.far_branch16().into()),
        OpKind::FarBranch32 => Some(i.far_branch32().into()),
        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64 => Some(i.near_branch_target()),
        // A far pointer has the segment behind it.
        _ if i.is_jmp_far_indirect() || i.is_call_far_indirect() => pointer(operands[0].address?, i.memory_size().size().checked_sub(2)?),
        _ => operands[0].value,
    };
    let mut why = None;
    let goes = match i.flow_control() {
        FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => Goes::Jumps { to: target() },
        FlowControl::ConditionalBranch => {
            let (taken, cause) = decide(&i, bits, with, know)?;
            why = Some(cause);
            if taken { Goes::Jumps { to: target() } } else { Goes::Falls }
        }
        // `syscall` and its like come back to the next instruction.
        FlowControl::Call | FlowControl::IndirectCall if i.op_count() > 0 => Goes::Calls(target()),
        FlowControl::Return if matches!(i.mnemonic(), Mnemonic::Ret | Mnemonic::Retf | Mnemonic::Iret | Mnemonic::Iretd | Mnemonic::Iretq) => {
            let size = info.used_memory().first().map_or(0, |m| m.memory_size().size());
            let sp = with.register(if bits == 64 { Register::RSP } else { Register::ESP });
            Goes::Returns(sp.filter(|_| matches!(size, 2 | 4 | 8)).and_then(|sp| pointer(sp, size)))
        }
        _ => Goes::On,
    };
    write(&i, &mut operands, know);
    let say = Say { i: &i, bits, with, know, operands: &operands };
    let sure = why.is_none();
    let fails = say.fails(goes, &surely);
    let works = fails.is_none();
    let mut sentence = fails.unwrap_or_else(|| say.sentence(goes, why, &reads, &writes));
    // Compilers end a function with a jump to the last one it calls.
    if let (Goes::Calls(to) | Goes::Jumps { to }, true) = (goes, sure) {
        let (words, arguments) = say.arguments(to, matches!(goes, Goes::Jumps { .. }));
        sentence.extend(words.into_iter().filter(|_| works));
        operands.extend(arguments);
    }
    Some(Reading { sentence, operands, goes, reads, writes })
}

fn reading(a: OpAccess) -> bool {
    matches!(a, OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite)
}
fn writing(a: OpAccess) -> bool {
    matches!(a, OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite)
}

/// What a register adds to an address. Nobody says where `fs` and `gs` begin.
fn place(r: Register, with: &dyn Values) -> Option<u64> {
    match r {
        Register::ES | Register::CS | Register::SS | Register::DS => Some(0),
        r if r.is_gpr() => with.register(r),
        _ => None,
    }
}

/// `bt [rcx], eax` and its like, where the bit can lie far from the address that is written.
fn finds_bit(i: &Instruction) -> bool {
    matches!(i.mnemonic(), Mnemonic::Bt | Mnemonic::Bts | Mnemonic::Btr | Mnemonic::Btc) && i.op0_kind() == OpKind::Memory && i.op1_kind() == OpKind::Register
}

/// `pop [rsp+8]` counts from where the stack is after it.
fn popped(i: &Instruction) -> u64 {
    if i.mnemonic() == Mnemonic::Pop && matches!(i.memory_base(), Register::ESP | Register::RSP) { i.memory_size().size() as u64 } else { 0 }
}

/// Where operand `k`, which is in memory, lies.
fn address(i: &Instruction, k: u32, with: &dyn Values) -> Option<u64> {
    let at = i.virtual_address(k, 0, |r, _, _| if i.is_vsib() && r.is_vector_register() { None } else { place(r, with) })?;
    let more = if finds_bit(i) {
        let (r, size) = (i.op1_register(), i.memory_size().size() as i64);
        let unused = 64 - 8 * r.size() as u32;
        let bit = (with.register(r)? << unused) as i64 >> unused;
        (bit.div_euclid(size * 8) * size) as u64
    } else {
        popped(i)
    };
    // It wraps where the address does.
    let bytes = [i.memory_base(), i.memory_index()].into_iter().find(|r| *r != Register::None).map_or(i.memory_displ_size() as usize, |r| r.size());
    Some(if more == 0 { at } else { at.wrapping_add(more) & (u64::MAX >> (64 - 8 * bytes.clamp(2, 8))) })
}

/// The register that counts the rounds of `rep` and `loop`, and that `jrcxz` looks at.
fn counter(i: &Instruction) -> Register {
    let string = |k: &OpKind| match k {
        OpKind::MemorySegSI | OpKind::MemorySegDI | OpKind::MemoryESDI => Some(16),
        OpKind::MemorySegESI | OpKind::MemorySegEDI | OpKind::MemoryESEDI => Some(32),
        OpKind::MemorySegRSI | OpKind::MemorySegRDI | OpKind::MemoryESRDI => Some(64),
        _ => None,
    };
    match i.op_kinds().find_map(|k| string(&k)).unwrap_or_else(|| i.op_code().address_size()) {
        16 => Register::CX,
        32 => Register::ECX,
        _ => Register::RCX,
    }
}

/// Whether a conditional branch is taken, and why.
fn decide(i: &Instruction, bits: u32, with: &dyn Values, know: &dyn Naming) -> Option<(bool, Vec<Word>)> {
    let cc = i.condition_code();
    let count = counter(i);
    let name = format!("{count:?}").to_lowercase();
    let counted = |n: u64| vec![Word::new(name, Tone::Name), quiet(" is "), Word::new(format!("{n:X}"), Tone::Number)];
    match i.mnemonic() {
        Mnemonic::Jcxz | Mnemonic::Jecxz | Mnemonic::Jrcxz => {
            let n = with.register(count)?;
            Some((n == 0, counted(n)))
        }
        Mnemonic::Loop | Mnemonic::Loope | Mnemonic::Loopne => {
            let n = with.register(count)?;
            if n == 1 || cc == ConditionCode::None {
                return Some((n != 1, counted(n)));
            }
            let flags = with.flags()?;
            Some((holds(cc, flags), because(i, bits, cc, flags, with, know)))
        }
        _ if cc != ConditionCode::None => {
            let flags = with.flags()?;
            Some((holds(cc, flags), because(i, bits, cc, flags, with, know)))
        }
        _ => None,
    }
}

const CF: u32 = 1;
const PF: u32 = 1 << 2;
const ZF: u32 = 1 << 6;
const SF: u32 = 1 << 7;
const OF: u32 = 1 << 11;

/// What decided a condition: the values that were compared, or else the flags.
fn because(i: &Instruction, bits: u32, cc: ConditionCode, flags: u32, with: &dyn Values, know: &dyn Naming) -> Vec<Word> {
    compared(i, bits, cc, flags, with, know).unwrap_or_else(|| vec![Word::new(flagged(cc, flags), Tone::Number)])
}

fn quiet(t: &str) -> Word {
    Word::new(t, Tone::Quiet)
}

/// The instructions before `ip`, the nearest first. Code cannot be read backwards for certain, so
/// this is the way most starts agree on.
fn before(ip: u64, bits: u32, with: &dyn Values) -> Vec<Instruction> {
    const BACK: u64 = 48;
    let mut code = [0; BACK as usize];
    let start = ip.wrapping_sub(BACK);
    if ip < BACK || with.read(start, &mut code) < code.len() {
        return vec![];
    }
    let way = |skip: usize| {
        let mut all: Vec<_> = Decoder::with_ip(bits, &code[skip..], start + skip as u64, DecoderOptions::NONE).into_iter().take_while(|i| !i.is_invalid()).collect();
        if all.last().is_none_or(|i| i.next_ip() != ip) {
            all.clear();
        }
        all.reverse();
        all
    };
    let ways: Vec<_> = (0..16).map(way).filter(|w| !w.is_empty()).collect();
    let votes = |w: &Vec<Instruction>| ways.iter().filter(|o| o[0] == w[0]).count();
    ways.iter().max_by_key(|w| (votes(w), w.len())).cloned().unwrap_or_default()
}

/// The instruction that left the flags, if it stands shortly before and what it used is still there.
fn decisive(ip: u64, bits: u32, with: &dyn Values) -> Option<Instruction> {
    let mut factory = InstructionInfoFactory::new();
    let (mut changed, mut stored) = (vec![], false);
    let last = before(ip, bits, with).into_iter().take(8).find(|b| {
        if b.rflags_modified() != 0 || b.flow_control() != FlowControl::Next {
            return true;
        }
        let info = factory.info(b);
        changed.extend(info.used_registers().iter().filter(|r| writing(r.access())).map(|r| r.register().full_register()));
        stored |= info.used_memory().iter().any(|m| writing(m.access()));
        false
    })?;
    if last.op_count() == 0 || last.flow_control() != FlowControl::Next {
        return None;
    }
    let info = factory.info(&last);
    let mut uses = info.used_registers().iter().map(|r| r.register().full_register());
    (!uses.any(|r| changed.contains(&r)) && !(stored && !info.used_memory().is_empty())).then_some(last)
}

/// A condition by the values that were compared, unless they do not explain the flags.
fn compared(i: &Instruction, bits: u32, cc: ConditionCode, flags: u32, with: &dyn Values, know: &dyn Naming) -> Option<Vec<Word>> {
    let last = decisive(i.ip(), bits, with)?;
    let mut operands: Vec<Operand> = (0..last.op_count()).map(|k| operand(&last, k, bits, with, know, &|at, n| word(with, at, n), false)).collect();
    write(&last, &mut operands, know);
    let (o, m) = (&operands[0], last.mnemonic());
    let a = o.value?;
    let size = o.size;
    let compares = m == Mnemonic::Cmp;
    let tests = m == Mnemonic::Test;
    let itself = tests && last.op0_kind() == OpKind::Register && last.op0_register() == last.op1_register();
    // What an instruction leaves in its first operand is compared with 0.
    let leaves = matches!(m, Mnemonic::Sub | Mnemonic::Add | Mnemonic::And | Mnemonic::Or | Mnemonic::Xor | Mnemonic::Dec | Mnemonic::Inc | Mnemonic::Neg | Mnemonic::Adc | Mnemonic::Sbb | Mnemonic::Shr | Mnemonic::Shl | Mnemonic::Sar);
    use ConditionCode as C;
    let equal = matches!(cc, C::e | C::ne);
    let b = if itself || leaves { 0 } else if compares || tests { operands.get(1)?.value? } else { return None };
    // Nothing is said that these flags contradict.
    let (left, right) = if tests && !itself { (a & b, 0) } else { (a, b) };
    let (is, sign) = (flags & ZF != 0, flags & SF != 0);
    let result = left.wrapping_sub(right) & mask(size);
    if (result == 0) != is || (result >> (size * 8 - 1) & 1 != 0) != sign {
        return None;
    }
    let (carry, overflow) = (flags & CF != 0, flags & OF != 0);
    let below = extended(left, size) < extended(right, size);
    if compares && ((left < right) != carry || below != (sign != overflow)) || !compares && !equal && (carry || overflow) {
        return None;
    }
    let signed = matches!(cc, C::l | C::ge | C::le | C::g);
    if !equal && !signed && !(compares && matches!(cc, C::b | C::ae | C::be | C::a)) && !(!compares && matches!(cc, C::s | C::ns)) {
        return None;
    }
    let number = |v: u64| {
        let s = extended(v, size);
        Word::new(if (signed || matches!(cc, C::s | C::ns)) && s < 0 { format!("-{:X}", s.unsigned_abs()) } else { format!("{v:X}") }, Tone::Number)
    };
    if tests && !itself {
        let second = if last.op1_kind() == OpKind::Register { operands[1].told() } else { number(b) };
        return Some(vec![o.told(), quiet(" & "), second, quiet(" is "), number(left)]);
    }
    let mut out = vec![o.told(), quiet(" is "), number(a)];
    if let Some(other) = operands.get(1).filter(|o| compares && !o.fixed(&last, 1)) {
        out.extend([quiet(" and "), other.told(), quiet(" is "), number(b)]);
    } else if equal {
        out.extend((a != b).then(|| [quiet(", not "), number(b)]).into_iter().flatten());
    } else if matches!(cc, C::s | C::ns) {
        // Its sign says it already.
    } else {
        let less = if signed { below } else { a < b };
        out.extend(if a == b { vec![] } else { vec![quiet(if less { ", less than " } else { ", more than " }), number(b)] });
    }
    Some(out)
}

fn mask(size: u8) -> u64 {
    u64::MAX >> (64 - 8 * size.clamp(1, 8) as u32)
}

/// With its sign, from the lowest `size` bytes.
fn extended(v: u64, size: u8) -> i64 {
    let unused = 64 - 8 * size.clamp(1, 8) as u32;
    (v << unused) as i64 >> unused
}

/// A number of up to 8 bytes from memory.
fn word(with: &dyn Values, at: u64, size: usize) -> Option<u64> {
    let mut b = [0; 8];
    (with.read(at, b.get_mut(..size)?) == size).then(|| u64::from_le_bytes(b))
}

/// Whether a condition such as that of `jbe` holds under these flags.
pub fn holds(cc: ConditionCode, flags: u32) -> bool {
    let on = |f| flags & f != 0;
    let less = on(SF) != on(OF);
    use ConditionCode as C;
    match cc {
        C::None => true,
        C::o => on(OF),
        C::no => !on(OF),
        C::b => on(CF),
        C::ae => !on(CF),
        C::e => on(ZF),
        C::ne => !on(ZF),
        C::be => on(CF) || on(ZF),
        C::a => !on(CF) && !on(ZF),
        C::s => on(SF),
        C::ns => !on(SF),
        C::p => on(PF),
        C::np => !on(PF),
        C::l => less,
        C::ge => !less,
        C::le => less || on(ZF),
        C::g => !less && !on(ZF),
    }
}

/// The flags that decided it.
fn flagged(cc: ConditionCode, flags: u32) -> String {
    let on = |f| flags & f != 0;
    let one = |name: &str, f| format!("{name} is {}", on(f) as u8);
    let less = if on(SF) != on(OF) { "sf and of differ" } else { "sf and of are equal" };
    use ConditionCode as C;
    match cc {
        C::None => String::new(),
        C::o | C::no => one("of", OF),
        C::b | C::ae => one("cf", CF),
        C::e | C::ne => one("zf", ZF),
        C::s | C::ns => one("sf", SF),
        C::p | C::np => one("pf", PF),
        C::be | C::a if on(CF) => "cf is 1".into(),
        C::be | C::a if on(ZF) => "zf is 1".into(),
        C::be | C::a => "cf and zf are 0".into(),
        C::l | C::ge => less.into(),
        C::le | C::g if on(ZF) => "zf is 1".into(),
        C::le | C::g if on(SF) != on(OF) => less.into(),
        C::le | C::g => format!("zf is 0, {less}"),
    }
}

/// Everything about an operand except how it is written.
fn operand(i: &Instruction, k: u32, bits: u32, with: &dyn Values, know: &dyn Naming, pointer: &dyn Fn(u64, usize) -> Option<u64>, write: bool) -> Operand {
    let mut o = Operand { span: 0..0, text: String::new(), name: None, address: None, base: None, size: 0, value: None, write };
    let named = |va: u64| if va > 0xFFFF { know.name(va) } else { None };
    let kind = i.op_kind(k);
    match kind {
        OpKind::Register => {
            let r = i.op_register(k);
            o.size = r.size() as u8;
            o.value = if r.is_gpr() { with.register(r) } else { None };
        }
        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64 => {
            o.size = (bits / 8) as u8;
            o.address = Some(i.near_branch_target());
            o.name = named(i.near_branch_target());
        }
        OpKind::FarBranch16 | OpKind::FarBranch32 => {
            let at = if kind == OpKind::FarBranch16 { i.far_branch16().into() } else { i.far_branch32() };
            (o.size, o.address) = (6, Some(at.into()));
        }
        OpKind::Immediate8 | OpKind::Immediate8_2nd | OpKind::Immediate16 | OpKind::Immediate8to16 | OpKind::Immediate32 | OpKind::Immediate8to32 | OpKind::Immediate64
        | OpKind::Immediate8to64 | OpKind::Immediate32to64 => {
            o.size = match kind {
                OpKind::Immediate8 | OpKind::Immediate8_2nd => 1,
                OpKind::Immediate16 | OpKind::Immediate8to16 => 2,
                OpKind::Immediate32 | OpKind::Immediate8to32 => 4,
                _ => 8,
            };
            let v = i.immediate(k) & (u64::MAX >> (64 - 8 * o.size as u32));
            o.value = Some(v);
            // An address in a program is as wide as its pointers.
            o.name = if o.size as u32 * 8 >= 32 { named(v) } else { None };
        }
        // What is left is in memory.
        _ => {
            o.size = u8::try_from(i.memory_size().size()).unwrap_or(0);
            o.address = address(i, k, with);
            o.base = match kind {
                OpKind::Memory if i.memory_base().is_gpr() && i.memory_index() == Register::None && !finds_bit(i) => {
                    let by = i.memory_displacement64();
                    // Only addresses of 8 bytes come with their sign.
                    let by = if i.memory_base().size() == 8 { by as i64 } else { by as i32 as i64 };
                    Some((i.memory_base().number() as u8, by + popped(i) as i64))
                }
                OpKind::MemorySegSI | OpKind::MemorySegESI | OpKind::MemorySegRSI => Some((6, 0)),
                OpKind::Memory => None,
                _ => Some((7, 0)),
            };
            let field = o.base.and_then(|(base, by)| know.field(i.ip(), base, by));
            o.name = field.or_else(|| named(o.address?));
            if matches!(o.size, 1..=8) {
                o.value = o.address.and_then(|a| pointer(a, o.size as usize));
            }
        }
    }
    o
}

/// Whether something begins there, other than at `sub+12`.
fn begins(name: &str) -> bool {
    name.rsplit_once('+').is_none_or(|n| n.1.is_empty() || n.1.bytes().any(|c| !c.is_ascii_hexdigit()))
}

/// Fill in how the operands are written, and where.
fn write(i: &Instruction, operands: &mut [Operand], know: &dyn Naming) {
    // The listing names only what begins at an address.
    let mut names = Names(vec![]);
    for (k, o) in operands.iter().enumerate() {
        let shown = match i.op_kind(k as u32) {
            OpKind::Memory => Some(i.memory_displacement64()).filter(|_| o.address.is_some() || o.base.is_some()),
            _ if o.address.is_some() => o.address,
            _ => o.value,
        };
        if let Some((at, name)) = shown.filter(|a| *a > 0xFFFF).and_then(|a| Some((a, know.name(a)?))).filter(|n| begins(&n.1)) {
            names.0.push((at, name));
        }
    }
    let mut fmt = formatter(Some(Box::new(names)));
    let mut text = String::new();
    fmt.format_mnemonic(i, &mut text);
    // `lods`, `scas` and `stos` are written without their register, which iced does not count.
    let hidden = i.is_string_instruction() && fmt.operand_count(i) < i.op_count();
    let memory = i.op_kinds().position(|k| k != OpKind::Register);
    for k in 0..fmt.operand_count(i) {
        if k == 0 {
            text.push(' ');
        } else {
            fmt.format_operand_separator(i, &mut text);
        }
        let from = text.len();
        if fmt.format_operand(i, &mut text, k).is_err() {
            return;
        }
        if let Some(o) = if hidden { memory } else { fmt.get_instruction_operand(i, k).ok().flatten().map(|n| n as usize) }.and_then(|n| operands.get_mut(n)) {
            (o.span, o.text) = (from..text.len(), text[from..].into());
        }
    }
}

impl Operand {
    /// What it is called, with the way to its memory.
    fn told(&self) -> Word {
        let text = self.name.as_ref().filter(|_| self.address.is_some()).unwrap_or(&self.text);
        // The size in front is for the assembler.
        let text = text.rfind(" ptr ").map_or(text.as_str(), |n| &text[n + 5..]);
        Word { text: text.into(), tone: Tone::Name, link: self.address.map(Link::Address), all: None }
    }

    fn fixed(&self, i: &Instruction, k: u32) -> bool {
        self.address.is_none() && i.op_kind(k) != OpKind::Register
    }
}

/// What an instruction puts where: into a register, or with `None` into the memory of `Reading::writes`.
/// Of two results it is the first one, such as the quotient. `None` if it has none or it is not known.
pub fn result(code: &[u8], ip: u64, bits: u32, with: &dyn Values) -> Option<(Option<Register>, u64)> {
    struct Nobody;
    impl Naming for Nobody {
        fn name(&self, _: u64) -> Option<String> {
            None
        }
        fn field(&self, _: u64, _: u8, _: i64) -> Option<String> {
            None
        }
        fn sig(&self, _: u64) -> Option<Arc<Sig>> {
            None
        }
    }
    let i = Decoder::with_ip(bits, code, ip, DecoderOptions::NONE).decode();
    let operands: Vec<_> = (0..i.op_count()).map(|k| operand(&i, k, bits, with, &Nobody, &|at, n| word(with, at, n), false)).collect();
    outcome(&i, bits, &operands, with)
}

fn outcome(i: &Instruction, bits: u32, operands: &[Operand], with: &dyn Values) -> Option<(Option<Register>, u64)> {
    if i.is_invalid() || i.is_string_instruction() && (i.has_rep_prefix() || i.has_repne_prefix()) {
        return None;
    }
    let size = operands.first().map_or(0, |o| o.size);
    let wide = size as u32 * 8;
    let value = |k: usize| operands.get(k)?.value;
    let (a, b) = (|| value(0), || value(1));
    // A number is as wide as what it goes with.
    let number = |k: usize| Some(extended(value(k)?, operands[k].size) as u64);
    let carry = || with.flags().map(|f| (f & CF) as u64);
    let to = |r: Register| move |v: u64| (Some(r), v & mask(r.size() as u8));
    let count = |k: usize| Some((value(k)? & if size == 8 { 63 } else { 31 }) as u32);
    let bit = || Some(b()? % wide as u64);
    let sp = if bits == 64 { Register::RSP } else { Register::ESP };
    use Mnemonic as M;
    // These name another register, or none.
    match i.mnemonic() {
        M::Mul | M::Imul if i.op_count() == 1 => {
            let by = |r: Register| with.register(r);
            let v = match size {
                1 if i.mnemonic() == M::Mul => by(Register::AL)? * a()?,
                1 => (extended(by(Register::AL)?, 1) * extended(a()?, 1)) as u64,
                2 => by(Register::AX)?.wrapping_mul(a()?),
                4 => by(Register::EAX)?.wrapping_mul(a()?),
                _ => by(Register::RAX)?.wrapping_mul(a()?),
            };
            return Some(to(match size {
                1 | 2 => Register::AX,
                4 => Register::EAX,
                _ => Register::RAX,
            })(v));
        }
        M::Div | M::Idiv => {
            let (high, low) = match size {
                1 => (Register::AH, Register::AL),
                2 => (Register::DX, Register::AX),
                4 => (Register::EDX, Register::EAX),
                _ => (Register::RDX, Register::RAX),
            };
            let (n, d) = ((with.register(high)? as u128) << wide | with.register(low)? as u128, a()?);
            let v = if i.mnemonic() == M::Div {
                u64::try_from(n.checked_div(d as u128)?).ok().filter(|v| *v <= mask(size))?
            } else {
                let unused = 128 - 2 * wide;
                let v = ((n << unused) as i128 >> unused).checked_div(extended(d, size) as i128)?;
                i64::try_from(v).ok().filter(|v| extended(*v as u64, size) == *v)? as u64
            };
            return Some(to(low)(v));
        }
        M::Cbw => return Some(to(Register::AX)(extended(with.register(Register::AL)?, 1) as u64)),
        M::Cwde => return Some(to(Register::EAX)(extended(with.register(Register::AX)?, 2) as u64)),
        M::Cdqe => return Some(to(Register::RAX)(extended(with.register(Register::EAX)?, 4) as u64)),
        M::Cwd => return Some(to(Register::DX)((extended(with.register(Register::AX)?, 2) >> 63) as u64)),
        M::Cdq => return Some(to(Register::EDX)((extended(with.register(Register::EAX)?, 4) >> 63) as u64)),
        M::Cqo => return Some(to(Register::RDX)((with.register(Register::RAX)? as i64 >> 63) as u64)),
        M::Leave => {
            let bp = if bits == 64 { Register::RBP } else { Register::EBP };
            return Some(to(bp)(word(with, with.register(bp)?, bp.size())?));
        }
        M::Push => {
            let size = i.stack_pointer_increment().unsigned_abs() as u8;
            return Some((None, number(0)? & mask(size)));
        }
        _ => {}
    }
    if i.op0_kind() == OpKind::Register && !i.op0_register().is_gpr() {
        return None;
    }
    let shift = |f: &dyn Fn(u64, u32) -> u64| {
        let (v, n) = (a()?, count(1)?);
        Some(if n == 0 { v } else { f(v, n) })
    };
    // Around `wide` bits, or with the carry around one more.
    let turn = |v: u128, n: u32, wide: u32| if n == 0 { v } else { v << n | v >> (wide - n) };
    let v = match i.mnemonic() {
        M::Mov | M::Movzx | M::Movnti | M::Movd | M::Movq | M::Movsb | M::Movsw | M::Movsq | M::Stosb | M::Stosw | M::Stosd | M::Stosq | M::Lodsb | M::Lodsw | M::Lodsd | M::Lodsq | M::Xchg => {
            b()?
        }
        M::Movsd if i.is_string_instruction() => b()?,
        M::Movsx | M::Movsxd => number(1)?,
        M::Lea => operands[1].address?,
        M::Pop => word(with, with.register(sp)?, i.stack_pointer_increment().unsigned_abs() as usize)?,
        // A register that is cleared this way need not be known.
        M::Xor | M::Sub if i.op0_kind() == OpKind::Register && i.op1_kind() == OpKind::Register && i.op0_register() == i.op1_register() => 0,
        M::Add | M::Xadd => a()?.wrapping_add(number(1)?),
        M::Adc => a()?.wrapping_add(number(1)?).wrapping_add(carry()?),
        M::Sub => a()?.wrapping_sub(number(1)?),
        M::Sbb => a()?.wrapping_sub(number(1)?).wrapping_sub(carry()?),
        M::And => a()? & number(1)?,
        M::Or => a()? | number(1)?,
        M::Xor => a()? ^ number(1)?,
        M::Not => !a()?,
        M::Neg => a()?.wrapping_neg(),
        M::Inc => a()?.wrapping_add(1),
        M::Dec => a()?.wrapping_sub(1),
        M::Imul if i.op_count() == 2 => a()?.wrapping_mul(b()?),
        M::Imul => b()?.wrapping_mul(number(2)?),
        M::Shl | M::Sal => shift(&|v, n| v << n)?,
        M::Shr => shift(&|v, n| v >> n)?,
        M::Sar => shift(&|v, n| (extended(v, size) >> n) as u64)?,
        M::Rol => turn(a()?.into(), count(1)? % wide, wide) as u64,
        M::Ror => turn(a()?.into(), (wide - count(1)? % wide) % wide, wide) as u64,
        M::Rcl => turn((carry()? as u128) << wide | a()? as u128, count(1)? % (wide + 1), wide + 1) as u64,
        M::Rcr => turn((carry()? as u128) << wide | a()? as u128, (wide + 1 - count(1)? % (wide + 1)) % (wide + 1), wide + 1) as u64,
        M::Shld | M::Shrd if size > 2 => {
            let (v, more, n) = (a()?, b()?, count(2)?);
            match i.mnemonic() {
                _ if n == 0 => v,
                M::Shld => v << n | more >> (wide - n),
                _ => v >> n | more << (wide - n),
            }
        }
        M::Bts => a()? | 1 << bit()?,
        M::Btr => a()? & !(1 << bit()?),
        M::Btc => a()? ^ 1 << bit()?,
        M::Bswap if size > 2 => a()?.swap_bytes() >> (64 - wide),
        M::Movbe => b()?.swap_bytes() >> (64 - wide),
        M::Popcnt => b()?.count_ones().into(),
        // Nothing is promised for 0.
        M::Bsf if b()? != 0 => b()?.trailing_zeros().into(),
        M::Bsr if b()? != 0 => b()?.ilog2().into(),
        M::Tzcnt => b()?.trailing_zeros().min(wide).into(),
        M::Lzcnt => (b()?.leading_zeros() + wide - 64).into(),
        M::Andn => !b()? & value(2)?,
        M::Blsi => b()? & b()?.wrapping_neg(),
        M::Blsr => b()? & b()?.wrapping_sub(1),
        M::Blsmsk => b()? ^ b()?.wrapping_sub(1),
        M::Rorx => turn(b()?.into(), (wide - count(2)? % wide) % wide, wide) as u64,
        M::Shlx => b()? << count(2)?,
        M::Shrx => b()? >> count(2)?,
        M::Sarx => (extended(b()?, size) >> count(2)?) as u64,
        M::Cmpxchg => {
            let own = with.register(match size {
                1 => Register::AL,
                2 => Register::AX,
                4 => Register::EAX,
                _ => Register::RAX,
            })?;
            if own == a()? { b()? } else { a()? }
        }
        _ if i.condition_code() != ConditionCode::None && i.flow_control() == FlowControl::Next => {
            let yes = holds(i.condition_code(), with.flags()?);
            // `setcc`, or `cmovcc`.
            if i.op_count() == 1 { yes as u64 } else if yes { b()? } else { a()? }
        }
        _ => return None,
    } & mask(size);
    Some((Some(i.op0_register()).filter(|_| i.op0_kind() == OpKind::Register), v))
}

/// Characters of a text in a sentence.
const LONG: usize = 60;

/// Puts one instruction into words.
struct Say<'a> {
    i: &'a Instruction,
    bits: u32,
    with: &'a dyn Values,
    know: &'a dyn Naming,
    operands: &'a [Operand],
}

impl Say<'_> {
    /// An address the program goes to.
    fn place(&self, to: Option<u64>) -> Word {
        let Some(a) = to else { return Word::new("an address that is not known", Tone::Plain) };
        // What an import is called says more than where it leads.
        let import = || self.operands.first().filter(|o| o.address != to && o.base.is_none()).and_then(|o| Some((o.address?, o.name.clone()?)));
        let name = self.know.name(a).filter(|n| self.know.sig(a).is_some() || !n.contains('+')).or_else(|| Some(import()?.1)).or_else(|| self.know.name(a));
        name.map_or_else(|| Word::new(format!("{a:X}"), Tone::Number), |n| Word::new(n, Tone::Name)).to(Link::Address(a))
    }

    /// A value: the text or the name it leads to, or the number.
    fn value(&self, v: u64, size: u8) -> Word {
        let number = Word::new(format!("{v:X}"), Tone::Number);
        if size as u32 * 8 != self.bits || v <= 0xFFFF || v == mask(size) {
            return number;
        }
        if let Some((t, more)) = moment::text(&|va, out| self.with.read(va, out), v, 40) {
            let say = |(t, more): (String, bool)| format!("\"{t}{}\"", if more { "…" } else { "" });
            let all = if more { moment::text(&|va, out| self.with.read(va, out), v, WHOLE).map(say) } else { None };
            return Word::new(say((t, more)), Tone::Text).to(Link::Address(v)).of(all);
        }
        self.know.name(v).map_or(number, |n| Word::new(n, Tone::Name)).to(Link::Address(v))
    }

    /// The arguments of a call: in words, and as operands that are not written. `entry`: the return
    /// address is on the stack already.
    fn arguments(&self, to: Option<u64>, entry: bool) -> (Vec<Word>, Vec<Operand>) {
        let import = || self.operands.first().and_then(|o| o.address).filter(|a| Some(*a) != to);
        let Some(sig) = to.and_then(|a| self.know.sig(a)).or_else(|| self.know.sig(import()?)) else { return (vec![], vec![]) };
        let (mut words, mut operands) = (vec![quiet("(")], vec![]);
        let params = call::arguments(&sig, self.bits, &|n, form| self.text(call::argument(n, Some(&sig), entry, self.with, self.bits)?, form, LONG));
        let size = (self.bits / 8) as u8;
        let of = |n: usize| call::argument(n, Some(&sig), entry, self.with, self.bits);
        for (n, arg) in params.iter().enumerate().filter(|(_, a)| !a.goes_on()) {
            if n > 0 {
                words.push(quiet(", "));
            }
            if arg.more() {
                words.push(quiet("…"));
                break;
            }
            // It may take two words of the stack.
            let high = params.get(n + 1).filter(|p| p.goes_on()).and_then(|_| of(n + 1));
            let value = of(n).map(|v| high.map_or(v, |h| h << 32 | v));
            let unknown = if matches!(arg.form, Form::Float(_)) { "a number" } else { "…" };
            let said = |v: u64, long: usize| call::shown(v, &arg.form, self.text(v, &arg.form, long).filter(|_| !arg.out).as_deref());
            words.push(value.map_or(quiet(unknown), |v| {
                let w = said(v, LONG);
                let all = w.text.ends_with("…\"").then(|| said(v, WHOLE).text);
                w.of(all)
            }));
            let (text, base) = match call::home(n, Some(&sig), self.bits) {
                call::Home::Register(r) => (format!("{r:?}").to_lowercase(), None),
                call::Home::Stack(by) => {
                    let sp = if self.bits == 64 { "rsp" } else { "esp" };
                    let by = by as i64 + if entry { size as i64 } else { 0 };
                    (match by { 0 => format!("[{sp}]"), 1..10 => format!("[{sp}+{by}]"), _ => format!("[{sp}+0x{by:X}]") }, Some((4, by)))
                }
            };
            let sp = || self.with.register(if self.bits == 64 { Register::RSP } else { Register::ESP });
            let address = base.and_then(|(_, by)| Some(sp()?.wrapping_add(by as u64)));
            operands.push(Operand { span: 0..0, text, name: Some(arg.name.clone()), address, base, size: if high.is_some() { 8 } else { size }, value, write: false });
        }
        words.push(quiet(")"));
        (words, operands)
    }

    /// The text at an address that a function takes for one, however short, up to `long` characters of it.
    fn text(&self, at: u64, form: &Form, long: usize) -> Option<String> {
        let mut b = vec![0; 2 * long + 2];
        let n = if at > 0xFFFF { self.with.read(at, &mut b) } else { 0 };
        b.truncate(n);
        let units: Vec<u16> = match form {
            Form::Text => b.iter().map(|&c| c.into()).collect(),
            Form::Wide => b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
            Form::Any | Form::To(_) => return moment::text(&|va, out| self.with.read(va, out), at, long).map(|t| t.0 + if t.1 { "…" } else { "" }),
            _ => return None,
        };
        let end = units.iter().position(|c| *c == 0);
        let text = String::from_utf16(&units[..end.unwrap_or(units.len()).min(long)]).ok().filter(|_| !units.is_empty())?;
        // What is not one, or in an encoding that nobody knows here, is shown by its address.
        let plain = |c: char| if c.is_control() { matches!(c, '\t' | '\n' | '\r') } else { c.is_ascii() || form == &Form::Wide };
        text.chars().all(plain).then(|| text + if end.is_none_or(|e| e > long) { "…" } else { "" })
    }

    /// Why it cannot work, if that can be told beforehand. `surely`: the memory it uses in any case.
    fn fails(&self, goes: Goes, surely: &[u64]) -> Option<Vec<Word>> {
        let bad = |t: String| Some(vec![Word::new("will fail: ", Tone::Bad), Word::new(t, Tone::Plain)]);
        let sp = self.with.register(if self.bits == 64 { Register::RSP } else { Register::ESP });
        let nothing = |a: u64| match a {
            ..0x1000 => Some("nothing can be"),
            // The stack grows when its next page is touched.
            _ if sp.is_some_and(|sp| sp.wrapping_sub(a) < 0x100_0000) => None,
            _ => self.with.missing(a).then_some("nothing is"),
        };
        if let Some((o, a, no)) = self.operands.iter().find_map(|o| o.address.filter(|a| surely.contains(a)).and_then(|a| Some((o, a, nothing(a)?)))) {
            return bad(format!("{} is {a:X}, where {no}", o.told().text));
        }
        // A target in the instruction itself is one for certain.
        let to = match goes {
            Goes::Jumps { to } | Goes::Calls(to) if matches!(self.i.op0_kind(), OpKind::Register | OpKind::Memory) => to,
            Goes::Returns(to) => to,
            _ => None,
        };
        if let Some((a, no)) = to.and_then(|a| Some((a, nothing(a)?))) {
            return bad(format!("it {} to {a:X}, where {no}", if matches!(goes, Goes::Returns(_)) { "returns" } else { "goes" }));
        }
        let divides = matches!(self.i.mnemonic(), Mnemonic::Div | Mnemonic::Idiv) && self.operands[0].value == Some(0);
        if divides { bad("it divides by 0".into()) } else { None }
    }

    fn sentence(&self, goes: Goes, why: Option<Vec<Word>>, reads: &[(u64, u8)], writes: &[(u64, u8)]) -> Vec<Word> {
        let mut out = match goes {
            Goes::Jumps { to } if why.is_some() => {
                let place = self.place(to);
                // Somewhere in the same function says nothing that the arrow does not show.
                if place.tone == Tone::Name && begins(&place.text) { vec![quiet("will jump to "), place] } else { vec![Word { text: "will jump".into(), tone: Tone::Plain, ..place }] }
            }
            Goes::Jumps { to } => vec![quiet("jumps to "), self.place(to)],
            Goes::Falls => vec![Word::new("will not jump", Tone::Plain)],
            Goes::Calls(to) => vec![quiet("calls "), self.place(to)],
            Goes::Returns(to) => vec![quiet("returns to "), self.place(to)],
            Goes::On => return self.effect(reads, writes),
        };
        if let Some(why) = why {
            out.push(quiet(", because "));
            out.extend(why);
        }
        out
    }

    /// What an instruction does that does not go anywhere.
    fn effect(&self, reads: &[(u64, u8)], writes: &[(u64, u8)]) -> Vec<Word> {
        let i = self.i;
        let touched = |a: u64| reads.iter().chain(writes).any(|t| t.0 == a);
        let memory = self.operands.iter().find(|o| o.address.is_some_and(touched));
        if i.is_string_instruction() && (i.has_rep_prefix() || i.has_repne_prefix()) {
            return if reads.is_empty() && writes.is_empty() { vec![] } else { self.repeated() };
        }
        let told = |o: &Operand| if o.told().text.is_empty() { self.place(o.address) } else { o.told() };
        if matches!(i.mnemonic(), Mnemonic::Cmp | Mnemonic::Test) {
            let side = |k: u32| {
                let o = &self.operands[k as usize];
                let Some(v) = o.value else { return vec![told(o)] };
                let v = self.value(v, o.size);
                if o.fixed(i, k) { vec![v] } else { vec![told(o), quiet(" ("), v, quiet(")")] }
            };
            if i.op0_kind() == OpKind::Register && i.op_kind(1) == OpKind::Register && i.op0_register() == i.op1_register() {
                return [vec![quiet("looks whether ")], side(0), vec![quiet(" is 0")]].concat();
            }
            if i.mnemonic() == Mnemonic::Cmp {
                return [vec![quiet("compares ")], side(0), vec![quiet(" with ")], side(1)].concat();
            }
            let (a, b) = (&self.operands[0], &self.operands[1]);
            let bits = a.value.zip(b.value).map(|(x, y)| Word::new(format!("{:X}", x & y), Tone::Number));
            // As a branch gives it for a reason: `eax & 8 is 0`.
            let mut out = vec![quiet("looks whether "), told(a), quiet(" & "), if b.fixed(i, 1) { side(1).remove(0) } else { told(b) }];
            out.extend(bits.into_iter().flat_map(|b| [quiet(" ("), b, quiet(")")]));
            out.push(quiet(" is 0"));
            return out;
        }
        let result = outcome(i, self.bits, self.operands, self.with);
        // As the listing calls it, if it stands there.
        let register = |r: Register| Word::new(if i.op0_register() == r { self.operands[0].text.clone() } else { format!("{r:?}").to_lowercase() }, Tone::Name);
        let size = self.operands.first().map_or(0, |o| o.size);
        match (i.mnemonic(), result, memory) {
            (Mnemonic::Sub | Mnemonic::Add, ..) if i.op0_register().full_register() == Register::RSP && i.op1_kind() != OpKind::Register && let Some(n) = self.operands[1].value => {
                // Compilers also add -80, which is a byte shorter.
                let n = if i.mnemonic() == Mnemonic::Sub { extended(n, size) } else { -extended(n, size) };
                let bytes = Word::new(format!("{:X} bytes", n.unsigned_abs()), Tone::Number);
                if n > 0 { vec![quiet("makes room for "), bytes, quiet(" on the stack")] } else { vec![quiet("takes "), bytes, quiet(" off the stack")] }
            }
            (Mnemonic::Push, v, _) => match v {
                Some((_, v)) => vec![quiet("puts "), self.value(v, (self.bits / 8) as u8), quiet(" on the stack")],
                None => vec![quiet("puts "), self.operands[0].told(), quiet(" on the stack")],
            },
            (Mnemonic::Pop, Some((Some(r), v)), _) => vec![quiet("takes "), self.value(v, size), quiet(" off the stack into "), register(r)],
            (_, Some((None, v)), Some(o)) => vec![quiet("writes "), self.value(v, o.size), quiet(" to "), told(o)],
            (Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx | Mnemonic::Movsxd | Mnemonic::Lodsb | Mnemonic::Lodsw | Mnemonic::Lodsd | Mnemonic::Lodsq, _, Some(o)) if !o.write => match o.value {
                Some(v) => vec![quiet("reads "), self.value(v, o.size), quiet(" from "), told(o)],
                None => vec![quiet("reads "), told(o)],
            },
            (_, Some((Some(r), v)), _) => vec![quiet("sets "), register(r), quiet(" to "), self.value(v, r.size() as u8)],
            (_, _, Some(o)) if o.write => vec![quiet("writes to "), told(o)],
            (_, _, Some(o)) => match o.value {
                Some(v) => vec![quiet("reads "), self.value(v, o.size), quiet(" from "), told(o)],
                None => vec![quiet("reads "), told(o)],
            },
            _ => vec![],
        }
    }

    /// `rep movs` and its like, with all of their rounds.
    fn repeated(&self) -> Vec<Word> {
        let i = self.i;
        let size = i.memory_size().size() as u64;
        let bytes = self.with.register(counter(i)).and_then(|n| n.checked_mul(size));
        let length = |before: &str| Word::new(bytes.map_or("memory".into(), |n| format!("{before}{n:X} {}", if n == 1 { "byte" } else { "bytes" })), Tone::Number);
        let at = |k: usize| self.operands.get(k).map_or(quiet(""), |o| self.place(o.address));
        let memory = self.operands.iter().position(|o| o.address.is_some()).unwrap_or(0);
        match i.mnemonic() {
            Mnemonic::Movsb | Mnemonic::Movsw | Mnemonic::Movsd | Mnemonic::Movsq => vec![quiet("copies "), length(""), quiet(" from "), at(1), quiet(" to "), at(0)],
            Mnemonic::Stosb | Mnemonic::Stosw | Mnemonic::Stosd | Mnemonic::Stosq => {
                let v = self.operands.get(1).and_then(|o| Some(self.value(o.value?, o.size))).unwrap_or(quiet("a value"));
                vec![quiet("fills "), length(""), quiet(" at "), at(0), quiet(" with "), v]
            }
            Mnemonic::Cmpsb | Mnemonic::Cmpsw | Mnemonic::Cmpsd | Mnemonic::Cmpsq => vec![quiet("compares "), length("up to "), quiet(" at "), at(0), quiet(" with "), at(1)],
            _ => vec![quiet("goes through "), length("up to "), quiet(" at "), at(memory)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::buffer::Buffer,
        re::{disasm, image::{self, Arch}},
    };

    /// Registers by number, flags, and memory from 1000 on that holds its own low address byte.
    #[derive(Default)]
    struct Fake {
        r: [u64; 16],
        flags: Option<u32>,
    }

    impl Values for Fake {
        fn register(&self, r: Register) -> Option<u64> {
            let v = self.r[r.full_register().number()];
            let v = if matches!(r, Register::AH | Register::CH | Register::DH | Register::BH) { v >> 8 } else { v };
            Some(v & (u64::MAX >> (64 - 8 * r.size())))
        }
        fn flags(&self) -> Option<u32> {
            self.flags
        }
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let n = if va < 0x1000 { 0 } else { 0x2000u64.saturating_sub(va).min(out.len() as u64) as usize };
            for (i, b) in out[..n].iter_mut().enumerate() {
                *b = (va as usize + i) as u8;
            }
            n
        }
    }

    struct Names;
    impl Naming for Names {
        fn name(&self, va: u64) -> Option<String> {
            match va {
                0x40_1000 => Some("Player::hit".into()),
                0x40_1000..0x40_2000 => Some(format!("Player::hit+{:X}", va - 0x40_1000)),
                _ => None,
            }
        }
        fn field(&self, _: u64, base: u8, disp: i64) -> Option<String> {
            (base == 3 && disp == 0x18).then(|| "Player.health".into())
        }
        fn sig(&self, _: u64) -> Option<Arc<Sig>> {
            None
        }
    }

    fn fake() -> Fake {
        let mut r = [0; 16];
        // rcx, rbx, rsp, rbp, rsi, rdi, r9
        for (i, v) in [(0, 0x40_1000), (1, 3), (3, 0x1100), (4, 0x1200), (5, 0x1_0000_1300), (6, 0x1400), (7, 0x1500), (9, 0x10)] {
            r[i] = v;
        }
        Fake { r, flags: Some(0) }
    }

    fn go(code: &[u8], bits: u32) -> Reading {
        super::read(code, 0x40_0000, bits, &fake(), &Names).unwrap_or_else(|| panic!("{code:X?}"))
    }

    #[test]
    fn memory_operands() {
        // Code, width, text, address, base, value, whether the first operand in memory is written.
        type Row = (&'static [u8], u32, &'static str, Option<u64>, Option<(u8, i64)>, Option<u64>, bool);
        let rows: &[Row] = &[
            (&[0x8B, 0x43, 0x18], 64, "[rbx+0x18]", Some(0x1118), Some((3, 0x18)), Some(0x1B1A_1918), false),
            (&[0x8B, 0x43, 0xF0], 64, "[rbx-0x10]", Some(0x10F0), Some((3, -0x10)), Some(0xF3F2_F1F0), false),
            (&[0x48, 0x89, 0x44, 0x24, 0x08], 64, "[rsp+8]", Some(0x1208), Some((4, 8)), Some(0x0F0E_0D0C_0B0A_0908), true),
            (&[0x48, 0x01, 0x03], 64, "[rbx]", Some(0x1100), Some((3, 0)), Some(0x0706_0504_0302_0100), true),
            (&[0x0F, 0xB7, 0x04, 0x8B], 64, "word ptr [rbx+rcx*4]", Some(0x110C), None, Some(0x0D0C), false),
            (&[0x42, 0x8A, 0x44, 0xCB, 0x01], 64, "[rbx+r9*8+1]", Some(0x1181), None, Some(0x81), false),
            // The address wraps at 32 bits when it has only 32.
            (&[0x67, 0x8B, 0x45, 0x00], 64, "[ebp]", Some(0x1300), Some((5, 0)), Some(0x0302_0100), false),
            (&[0x67, 0x8B, 0x45, 0xFF], 64, "[ebp-1]", Some(0x12FF), Some((5, -1)), Some(0x0201_00FF), false),
            (&[0x8B, 0x45, 0xFC], 32, "[ebp-4]", Some(0x12FC), Some((5, -4)), Some(0xFFFE_FDFC), false),
            // Relative to the next instruction, and absolute.
            (&[0x48, 0x8B, 0x05, 0xF9, 0x0F, 0, 0], 64, "[Player::hit]", Some(0x40_1000), None, None, false),
            (&[0xA1, 0x00, 0x11, 0, 0], 32, "[0x1100]", Some(0x1100), None, Some(0x0302_0100), false),
            (&[0xC7, 0x05, 0x04, 0x11, 0, 0, 1, 0, 0, 0], 32, "dword ptr [0x1104]", Some(0x1104), None, Some(0x0706_0504), true),
            // Nobody knows where these segments begin.
            (&[0x65, 0x48, 0x8B, 0x04, 0x25, 0x30, 0, 0, 0], 64, "gs:[0x30]", None, None, None, false),
            (&[0x64, 0xA1, 0x30, 0, 0, 0], 32, "fs:[0x30]", None, None, None, false),
            // Bits 3 and 10 are in the operand itself. The register is part of the address all the same.
            (&[0x0F, 0xA3, 0x0B], 64, "[rbx]", Some(0x1100), None, Some(0x0302_0100), false),
            (&[0x44, 0x0F, 0xAB, 0x4B, 0x18], 64, "[rbx+0x18]", Some(0x1118), None, Some(0x1B1A_1918), true),
            // Counted from where the stack is after it.
            (&[0x8F, 0x44, 0x24, 8], 64, "qword ptr [rsp+8]", Some(0x1210), Some((4, 0x10)), Some(0x1716_1514_1312_1110), true),
            (&[0x8F, 0x44, 0x24, 8], 32, "dword ptr [esp+8]", Some(0x120C), Some((4, 0xC)), Some(0x0F0E_0D0C), true),
            // Wider than what is shown as a number, and nothing that is read at all.
            (&[0x0F, 0x29, 0x03], 64, "[rbx]", Some(0x1100), Some((3, 0)), None, true),
            (&[0x48, 0x8D, 0x43, 0x18], 64, "[rbx+0x18]", Some(0x1118), Some((3, 0x18)), None, false),
        ];
        for (code, bits, text, address, base, value, write) in rows {
            let r = go(code, *bits);
            let o = r.operands.iter().find(|o| o.text.contains('[')).unwrap_or_else(|| panic!("{r:?}"));
            assert_eq!((&*o.text, o.address, o.base, o.value, o.write), (*text, *address, *base, *value, *write), "{code:X?}");
            let there: Vec<_> = address.filter(|_| o.size > 0).map(|a| (a, o.size)).into_iter().collect();
            assert_eq!(r.writes, if *write { there.clone() } else { vec![] }, "{text}");
            match code[..] {
                // add and bts read what they write, and pop reads the stack.
                [0x48, 0x01, ..] | [_, 0x0F, 0xAB, ..] => assert_eq!(r.reads, there),
                [0x8F, ..] => assert_eq!(r.reads, [(0x1200, *bits as u8 / 8)]),
                _ => assert_eq!(r.reads, if *write { vec![] } else { there }, "{text}"),
            }
            assert_eq!(o.name.as_deref(), match text.contains("Player") {
                true => Some("Player::hit"),
                false if *base == Some((3, 0x18)) => Some("Player.health"),
                false => None,
            });
        }
    }

    #[test]
    fn what_is_not_written_in_the_text() {
        // push rax, pop rax
        assert_eq!(go(&[0x50], 64).writes, [(0x11F8, 8)]);
        assert_eq!(go(&[0x58], 64).reads, [(0x1200, 8)]);
        assert_eq!(go(&[0x50], 32).writes, [(0x11FC, 4)]);
        // movsd, once and repeated: the first round, or none if there is none.
        let r = go(&[0xA5], 64);
        assert_eq!((r.reads, r.writes), (vec![(0x1400, 4)], vec![(0x1500, 4)]));
        let r = go(&[0xF3, 0xA5], 64);
        assert_eq!((r.reads, r.writes), (vec![(0x1400, 4)], vec![(0x1500, 4)]));
        let mut none = fake();
        none.r[1] = 0x1_0000_0000;
        let r = super::read(&[0xF3, 0xA5], 0, 32, &none, &Names).unwrap();
        assert_eq!((r.reads, r.writes), (vec![], vec![]));
        let r = super::read(&[0xF3, 0xA5], 0, 64, &none, &Names).unwrap();
        assert_eq!(r.reads.len(), 1, "all 64 bits count here");
        // fxsave writes 512 bytes, nop and lea read none.
        assert_eq!(go(&[0x0F, 0xAE, 0x03], 64).writes, [(0x1100, 128), (0x1180, 128), (0x1200, 128), (0x1280, 128)]);
        assert!(go(&[0x0F, 0x1F, 0x03], 64).reads.is_empty());
        // Registers and numbers.
        let r = go(&[0x83, 0xC1, 0xFF], 64);
        let all: Vec<_> = r.operands.iter().map(|o| (&*o.text, o.value, o.write)).collect();
        assert_eq!(all, [("ecx", Some(3), true), ("0xFFFFFFFF", Some(0xFFFF_FFFF), false)]);
    }

    /// Every byte the processor changes is one that was named, however far away the bit is.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn bits_are_where_the_processor_finds_them() {
        struct Two(u64, u64);
        impl Values for Two {
            fn register(&self, r: Register) -> Option<u64> {
                let v = if r.full_register() == Register::RCX { self.0 } else { self.1 };
                Some(v & (u64::MAX >> (64 - 8 * r.size())))
            }
            fn flags(&self) -> Option<u32> {
                None
            }
            fn read(&self, _: u64, _: &mut [u8]) -> usize {
                0
            }
        }
        let mut memory = [0u64; 64];
        let middle = &raw mut memory[32] as u64;
        for bit in -2000i64..2000 {
            // btc word, dword and qword [rcx], with what lies above the register's end set to something else.
            for (code, size, v) in [(&[0x66, 0x0F, 0xBB, 0x11][..], 2, bit as u16 as u64 | 0xABCD_0000), (&[0x0F, 0xBB, 0x11], 4, bit as u32 as u64 | 0xABCD << 32), (&[0x48, 0x0F, 0xBB, 0x11], 8, bit as u64)] {
                unsafe {
                    match size {
                        2 => std::arch::asm!("btc word ptr [{}], {:x}", in(reg) middle, in(reg) v),
                        4 => std::arch::asm!("btc dword ptr [{}], {:e}", in(reg) middle, in(reg) v),
                        _ => std::arch::asm!("btc qword ptr [{}], {}", in(reg) middle, in(reg) v),
                    }
                }
                let i = memory.iter().position(|m| *m != 0).unwrap();
                let at = middle - 32 * 8 + i as u64 * 8 + memory[i].trailing_zeros() as u64 / 8;
                memory[i] = 0;
                let r = super::read(code, 0, 64, &Two(middle, v), &Names).unwrap();
                assert!(matches!(r.writes[..], [(a, s)] if s == size && (a..a + s as u64).contains(&at)), "bit {bit} of {size} bytes: {:X?}, not {at:X}", r.writes);
                assert_eq!((&r.reads, r.operands[0].address), (&r.writes, Some(r.writes[0].0)));
            }
        }
        // It wraps at 32 bits, and an unknown register leaves it open.
        let r = super::read(&[0x0F, 0xBB, 0x11], 0, 32, &Two(4, -64i64 as u64), &Names).unwrap();
        assert_eq!(r.writes, [(0xFFFF_FFFC, 4)]);
        struct One;
        impl Values for One {
            fn register(&self, r: Register) -> Option<u64> {
                (r == Register::RCX).then_some(0x1000)
            }
            fn flags(&self) -> Option<u32> {
                None
            }
            fn read(&self, _: u64, _: &mut [u8]) -> usize {
                0
            }
        }
        let r = super::read(&[0x0F, 0xBB, 0x11], 0, 64, &One, &Names).unwrap();
        assert_eq!((r.writes, r.operands[0].address), (vec![], None));
    }

    /// `lods`, `scas` and `stos` are written without their register.
    #[test]
    fn string_instructions() {
        for (bits, si, di) in [(64, "[rsi]", "[rdi]"), (32, "[esi]", "[edi]")] {
            // Name, code, and the texts of the operands in their order.
            for (code, texts, said) in [
                (&[0xAC][..], ["", si], "reads 0 from _"), (&[0xAD], ["", si], "reads 3020100 from _"), (&[0xAE], ["", di], "reads 0 from _"), (&[0xF2, 0xAE], ["", di], "goes through up to 3 bytes at 1500"),
                (&[0xAA], [di, ""], "writes 0 to _"), (&[0xF3, 0xAB], [di, ""], "fills C bytes at 1500 with 401000"), (&[0xA4], [di, si], "writes 0 to _"), (&[0xF3, 0xA4], [di, si], "copies 3 bytes from 1400 to 1500"),
                (&[0xA6], [si, di], "reads 0 from _"),
            ] {
                let r = go(code, bits);
                let line = disasm::disassemble(&Buffer::from_vec(code.to_vec()).snapshot(), None, disasm::Mode { arch: if bits == 64 { Arch::X64 } else { Arch::X86 }, thumb: false }, 0, 1)[0].text();
                for (o, text) in r.operands.iter().zip(texts) {
                    assert!(o.text.ends_with(text) && o.text.is_empty() == text.is_empty(), "{line}: {:?}", r.operands);
                    assert_eq!(line[o.span.clone()], o.text, "{line}");
                    assert_eq!(o.address, match text.get(2..4) { Some("si") => Some(0x1400), Some(_) => Some(0x1500), None => None }, "{line}");
                }
                let first = r.operands.iter().find(|o| o.address.is_some()).unwrap();
                // The accumulator holds an address that has a name.
                let said = if bits == 32 { said.replace("401000", "Player::hit") } else { said.into() };
                assert_eq!(crate::re::phrase::plain(&r.sentence), said.replace('_', first.text.rsplit(' ').next().unwrap()), "{line}");
            }
        }
    }

    #[test]
    fn nothing_is_said_about_memory_nobody_touches() {
        // Three ways to fill space, prefetcht0, cldemote, and rep movsd that has no round left.
        for code in [&[0x0F, 0x1F, 0x43, 8][..], &[0x0F, 0x1F, 0x44, 0, 0], &[0x66, 0x0F, 0x1F, 0x84, 0, 0, 0x10, 0, 0], &[0x0F, 0x18, 0x0B], &[0x0F, 0x1C, 0x03]] {
            let r = go(code, 64);
            assert_eq!((r.sentence, r.reads, r.writes), (vec![], vec![], vec![]), "{code:X?}");
        }
        let mut none = fake();
        none.r[1] = 0;
        assert_eq!(super::read(&[0xF3, 0xA5], 0, 64, &none, &Names).unwrap().sentence, []);
        assert_eq!(crate::re::phrase::plain(&go(&[0x0F, 0xAE, 0x03], 64).sentence), "writes to [rbx]", "also when it is larger than an operand can say");
    }

    #[test]
    fn calls_jumps_and_returns() {
        let at = |code: &[u8], bits| go(code, bits).goes;
        for bits in [32, 64] {
            assert_eq!(at(&[0xE8, 0xFB, 0x0F, 0, 0], bits), Goes::Calls(Some(0x40_1000)));
            assert_eq!(at(&[0xE9, 0xFB, 0xFF, 0xFF, 0xFF], bits), Goes::Jumps { to: Some(0x40_0000) });
            assert_eq!(at(&[0xFF, 0xD0], bits), Goes::Calls(Some(0x40_1000)));
            assert_eq!(at(&[0xFF, 0xE0], bits), Goes::Jumps { to: Some(0x40_1000) });
        }
        assert_eq!(at(&[0xFF, 0x53, 0x18], 64), Goes::Calls(Some(0x1F1E_1D1C_1B1A_1918)));
        assert_eq!(at(&[0xFF, 0x63, 0x18], 32), Goes::Jumps { to: Some(0x1B1A_1918) });
        assert_eq!(at(&[0xFF, 0x25, 0, 0, 0, 0], 64), Goes::Jumps { to: None }, "from memory that is not there");
        assert_eq!(at(&[0xC3], 64), Goes::Returns(Some(0x0706_0504_0302_0100)));
        assert_eq!(at(&[0xC3], 32), Goes::Returns(Some(0x0302_0100)));
        assert_eq!(at(&[0xC2, 8, 0], 32), Goes::Returns(Some(0x0302_0100)));
        assert_eq!(at(&[0xCB], 32), Goes::Returns(Some(0x0302_0100)));
        assert_eq!(at(&[0x48, 0xCF], 64), Goes::Returns(Some(0x0706_0504_0302_0100)));
        // Into 64-bit code, and through a far pointer.
        assert_eq!(at(&[0xEA, 0x00, 0x10, 0x40, 0x00, 0x33, 0x00], 32), Goes::Jumps { to: Some(0x40_1000) });
        assert_eq!(at(&[0xFF, 0x2B], 32), Goes::Jumps { to: Some(0x0302_0100) });
        // syscall, int3, nop
        assert_eq!([at(&[0x0F, 0x05], 64), at(&[0xCC], 64), at(&[0x90], 64)], [Goes::On; 3]);

        let say = |code: &[u8]| crate::re::phrase::plain(&go(code, 64).sentence);
        assert_eq!(say(&[0xE8, 0xFB, 0x0F, 0, 0]), "calls Player::hit");
        assert_eq!(say(&[0x74, 0x10]), "will not jump, because zf is 0");
        assert_eq!(say(&[0x75, 0x10]), "will jump, because zf is 0");
        assert_eq!(say(&[0x8B, 0x43, 0x18]), "reads 1B1A1918 from Player.health");
        assert_eq!(say(&[0x90]), "");
        assert_eq!(super::read(&[0x0F], 0, 64, &fake(), &Names), None);
        assert_eq!(super::read(&[], 0, 64, &fake(), &Names), None);
        assert_eq!(super::read(&[0x74, 0x10], 0, 64, &Fake { flags: None, ..fake() }, &Names), None);
    }

    /// What the processor itself makes of each condition, as a bit per condition in their order.
    #[cfg(target_arch = "x86_64")]
    fn processor(flags: u32) -> u16 {
        let mut out = [0u8; 16];
        unsafe {
            std::arch::asm!(
                "pushfq", "pop {old}", "mov {new}, {old}", "and {new}, {keep}", "or {new}, {flags}", "push {new}", "popfq",
                "seto [{o}]", "setno [{o}+1]", "setb [{o}+2]", "setae [{o}+3]", "sete [{o}+4]", "setne [{o}+5]", "setbe [{o}+6]", "seta [{o}+7]",
                "sets [{o}+8]", "setns [{o}+9]", "setp [{o}+10]", "setnp [{o}+11]", "setl [{o}+12]", "setge [{o}+13]", "setle [{o}+14]", "setg [{o}+15]",
                "push {old}", "popfq",
                old = out(reg) _, new = out(reg) _, keep = in(reg) !((CF | PF | ZF | SF | OF) as u64), flags = in(reg) flags as u64, o = in(reg) out.as_mut_ptr(),
            );
        }
        out.iter().enumerate().fold(0, |all, (i, b)| all | (*b as u16) << i)
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn every_condition_under_all_flags() {
        for n in 0..32u32 {
            let flags = [CF, PF, ZF, SF, OF].iter().enumerate().map(|(i, f)| if n >> i & 1 != 0 { *f } else { 0 }).sum::<u32>();
            let truth = processor(flags);
            for bits in [32, 64] {
                for cc in 0..16u8 {
                    let taken = truth >> cc & 1 != 0;
                    for code in [&[0x70 | cc, 0x10][..], &[0x0F, 0x80 | cc, 0x0C, 0, 0, 0]] {
                        let r = super::read(code, 0x40_0000, bits, &Fake { flags: Some(flags | 0x202), ..fake() }, &Names).unwrap();
                        assert_eq!(r.goes, if taken { Goes::Jumps { to: Some(0x40_0012) } } else { Goes::Falls }, "condition {cc:X}, flags {flags:X}");
                        let said = crate::re::phrase::plain(&r.sentence);
                        // The reason it gives has to be true.
                        for (name, f) in [("cf", CF), ("pf", PF), ("zf", ZF), ("sf", SF), ("of", OF)] {
                            assert!(!said.contains(&format!("{name} is {}", (flags & f == 0) as u8)), "{said}, flags {flags:X}");
                        }
                        assert!(!said.contains("differ") || (flags & SF != 0) != (flags & OF != 0), "{said}");
                        assert!(!said.contains("equal") || (flags & SF != 0) == (flags & OF != 0), "{said}");
                    }
                }
                // loopne, loope, loop, jecxz or jrcxz: each looks at a register, some at zf too.
                for count in [0u64, 1, 2, 0x1_0000_0000, 0x1_0000_0001] {
                    let short = |narrow: bool| if narrow { count as u32 as u64 } else { count };
                    for (narrow, prefix) in [(bits == 32, &[][..]), (true, &[0x67][..])].into_iter().take(if bits == 64 { 2 } else { 1 }) {
                        let n = short(narrow);
                        let mut with = Fake { flags: Some(flags), ..fake() };
                        with.r[1] = count;
                        let zf = flags & ZF != 0;
                        for (op, taken) in [(0xE0, n != 1 && !zf), (0xE1, n != 1 && zf), (0xE2, n != 1), (0xE3, n == 0)] {
                            let code = [prefix, &[op, 0x10]].concat();
                            let r = super::read(&code, 0x40_0000, bits, &with, &Names).unwrap();
                            assert_eq!(r.goes != Goes::Falls, taken, "{op:X}, count {count:X}, {bits} bits, narrow {narrow}, flags {flags:X}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn whatever_the_bytes_are() {
        let (mut x, mut read) = (7u64, 0);
        for n in 0..400_000 {
            // xorshift64
            (x ^= x << 13, x ^= x >> 7, x ^= x << 17);
            let code: Vec<u8> = x.to_le_bytes().into_iter().chain((x ^ x >> 11).to_le_bytes()).collect();
            let with = Fake { flags: (n % 3 != 0).then_some(x as u32), ..fake() };
            if let Some(r) = super::read(&code[..1 + n % 15], x, if n & 1 == 0 { 64 } else { 32 }, &with, &Names) {
                read += 1;
                let touched: Vec<_> = r.reads.iter().chain(&r.writes).collect();
                assert!(touched.iter().all(|a| (1..=128).contains(&a.1)));
                // What is said about operands agrees with the lists, and with how they are written.
                let i = Decoder::with_ip(if n & 1 == 0 { 64 } else { 32 }, &code, x, DecoderOptions::NONE).decode();
                for (k, o) in r.operands.iter().enumerate() {
                    let memory = matches!(i.op_kind(k as u32), OpKind::Memory | OpKind::MemorySegSI | OpKind::MemorySegESI | OpKind::MemorySegRSI | OpKind::MemorySegDI | OpKind::MemorySegEDI
                        | OpKind::MemorySegRDI | OpKind::MemoryESDI | OpKind::MemoryESEDI | OpKind::MemoryESRDI);
                    assert!(o.text.is_empty() || o.text.contains('[') == memory, "{i}: {:?}", r.operands);
                    let base = o.base.and_then(|(b, by)| Some(with.r[b as usize].wrapping_add(by as u64) ^ o.address?));
                    assert_eq!(base.unwrap_or(0) & 0xFFFF, 0, "{i}: {o:X?}");
                    if memory && o.size > 0 && !touched.is_empty() && i.mnemonic() != Mnemonic::Lea {
                        assert!(o.address.is_none_or(|a| touched.iter().any(|t| t.0 == a)), "{i}: {o:X?}, {touched:X?}");
                    }
                }
                // Memory is spoken of only when it is touched.
let first = r.sentence.first().map_or("", |w| &w.text);
                assert!(r.goes != Goes::On || !touched.is_empty() || !["reads ", "writes ", "writes to ", "copies ", "fills ", "goes through "].contains(&first), "{i}: {:?}", r.sentence);
                assert!(r.sentence.last().is_none_or(|w| !w.text.is_empty()), "{i}");
            }
        }
        assert!(read > 100_000, "{read}");
    }

    /// Operands stand where the listing has them.
    #[test]
    fn operands_stand_where_the_listing_writes_them() {
        struct Of(Arc<image::Image>);
        impl Naming for Of {
            fn name(&self, va: u64) -> Option<String> {
                self.0.locate(va)
            }
            fn field(&self, _: u64, _: u8, _: i64) -> Option<String> {
                None
            }
            fn sig(&self, _: u64) -> Option<Arc<Sig>> {
                None
            }
        }
        for (path, arch) in [("C:/Windows/System32/kernel32.dll", Arch::X64), ("C:/Windows/SysWOW64/kernel32.dll", Arch::X86)] {
            let Ok(data) = std::fs::read(path) else { continue };
            let image = Arc::new(image::parse(&data).unwrap());
            let snap = Buffer::from_vec(data).snapshot();
            let text = image.sections.iter().find(|s| s.exec).unwrap();
            let know = Of(image.clone());
            let with = Fake { flags: Some(ZF), ..fake() };
            let (mut seen, start) = (0, std::time::Instant::now());
            for i in disasm::disassemble(&snap, Some(&image), disasm::Mode { arch, thumb: false }, text.offset, 60_000) {
                let Some(r) = super::read(&snap.slice(i.offset..i.offset + i.len), i.va, disasm::bitness(arch), &with, &know) else { continue };
                let line = i.text();
                for o in r.operands.iter().filter(|o| !o.span.is_empty()) {
                    assert_eq!(line.get(o.span.clone()), Some(&*o.text), "{line}");
                    seen += 1;
                }
            }
            println!("{seen} operands of {path} in {:?}", start.elapsed());
            assert!(seen > 50_000, "{seen}");
        }
    }
}
