//! How the instructions of one function follow each other, and where its stack pointer stands at
//! each. A PDB says where a variable lies in a finished frame; this says where that is right now,
//! also while the frame is being built or taken down.
use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use std::{collections::HashMap, ops::Range};

/// What an instruction does to the stack pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// The stack shrinks by this many bytes, or grows if negative.
    By(i32),
    /// It is set to the frame pointer plus this.
    FromFrame(i32),
    /// It is rounded down, by an amount that nobody can know ahead.
    Align,
    /// It grows by what `eax` holds.
    Alloc,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Frame {
    Unset,
    /// The register was given its value for this function: how far it is above the return address,
    /// if that is known.
    Set(Option<i32>),
}

/// Where the stack pointer stands.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Depth {
    /// This many bytes below the return address, or below where it was rounded to.
    pub below: i32,
    /// Whether it was rounded down. The variables of such a function lie below that place.
    pub aligned: bool,
}

struct Node {
    at: u32,
    /// Which operation, with the kinds of its operands.
    code: Code,
    step: Step,
    /// Before the instruction.
    depth: Option<Depth>,
    frame: Option<Frame>,
    sets: Option<Frame>,
    /// Up to two instructions that can come next, by number.
    next: [u32; 2],
    /// An `int3`, which fills the room behind a function or a call that does not return.
    filler: bool,
    /// It goes to an address that does not show here, such as a case of a `switch`.
    leaps: bool,
}

const NONE: u32 = u32::MAX;
/// Most instructions looked at. Longer functions have their first part followed.
const LONGEST: usize = 1 << 18;

#[derive(Default)]
pub struct Flow {
    nodes: Vec<Node>,
    /// Arguments that x64 code puts in the room its caller left for them: offset from the return address.
    homes: Vec<i32>,
}

/// What is known about the stack before one instruction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stack {
    pub depth: Option<Depth>,
    /// `None` while the frame pointer belongs to the caller.
    pub frame: Option<Option<i32>>,
}

impl Flow {
    /// `read` gives code by address. `frame` is the register the function keeps as frame pointer, `body`
    /// how far the stack pointer is below the return address once the frame stands.
    pub fn new(range: &Range<u32>, ptr: u32, frame: Register, body: i32, read: &dyn Fn(Range<u32>) -> Vec<u8>) -> Self {
        let code = read(range.start..range.end.min(range.start.saturating_add(LONGEST as u32 * 4)));
        let decoder = Decoder::with_ip(ptr * 8, &code, range.start as u64, DecoderOptions::NONE);
        let list: Vec<Instruction> = decoder.into_iter().take(LONGEST).collect();
        let number: HashMap<u32, u32> = list.iter().enumerate().map(|(i, x)| (x.ip32(), i as u32)).collect();
        let mut callees = HashMap::new();
        let mut nodes: Vec<Node> = vec![];
        // Large frames are made with their size in `eax`.
        let mut eax = None;
        for (n, i) in list.iter().enumerate() {
            let (step, sets) = effect(i, ptr, frame, &mut |to| *callees.entry(to).or_insert_with(|| callee(to, ptr, frame, read)));
            let step = match (step, eax) {
                (Step::Alloc, Some(n)) => Step::By(0i32.wrapping_sub(n)),
                (Step::Alloc, None) => Step::Unknown,
                _ => step,
            };
            if i.op0_register().full_register32() == Register::EAX && i.op0_kind() == OpKind::Register {
                eax = (i.mnemonic() == Mnemonic::Mov && i.op1_kind() == OpKind::Immediate32).then(|| i.immediate32() as i32);
            }
            let after = if n + 1 < list.len() { n as u32 + 1 } else { NONE };
            let to = || if i.op0_kind() == OpKind::FarBranch16 || i.op0_kind() == OpKind::FarBranch32 { NONE } else { number.get(&(i.near_branch_target() as u32)).copied().unwrap_or(NONE) };
            let next = match i.flow_control() {
                FlowControl::UnconditionalBranch => [to(), NONE],
                FlowControl::ConditionalBranch | FlowControl::XbeginXabortXend => [after, to()],
                FlowControl::Return | FlowControl::IndirectBranch | FlowControl::Exception => [NONE; 2],
                FlowControl::Interrupt if i.mnemonic() == Mnemonic::Int3 || i.immediate8() == 0x29 => [NONE; 2],
                _ => [after, NONE],
            };
            nodes.push(Node { at: i.ip32(), code: i.code(), step, depth: None, frame: None, sets, next, filler: i.mnemonic() == Mnemonic::Int3, leaps: i.flow_control() == FlowControl::IndirectBranch });
        }
        // A function returns with the stack as it found it, which tells what calls before that did.
        let ends: Vec<usize> = list.iter().enumerate().filter(|i| i.1.flow_control() == FlowControl::Return).map(|i| i.0).collect();
        let mut flow = Self { nodes, homes: vec![] };
        flow.follow(&ends);
        flow.behind(body);
        for (n, i) in list.iter().enumerate().take(64).filter(|i| ptr == 8 && i.1.op0_kind() == OpKind::Memory && i.1.memory_base() == Register::RSP && i.1.op1_kind() == OpKind::Register) {
            let up = flow.nodes[n].depth.filter(|d| !d.aligned).map(|d| (i.memory_displacement64() as i32).wrapping_sub(d.below));
            let by = [(8, Register::RCX, Register::XMM0), (16, Register::RDX, Register::XMM1), (24, Register::R8, Register::XMM2), (32, Register::R9, Register::XMM3)];
            flow.homes.extend(up.filter(|up| by.iter().any(|b| b.0 == *up && (b.1 == i.op1_register().full_register() || b.2 == i.op1_register()))));
        }
        flow
    }

    fn follow(&mut self, ends: &[usize]) {
        if self.nodes.is_empty() {
            return;
        }
        self.nodes[0].depth = Some(Depth::default());
        self.nodes[0].frame = Some(Frame::Unset);
        // Where two ways do not agree, or do not end where they began, nothing said here is certain.
        if !self.forward(vec![0]) || ends.iter().any(|&e| self.nodes[e].depth.is_some_and(|d| d != Depth::default())) {
            return self.nodes.iter_mut().for_each(|n| n.depth = None);
        }
        for _ in 0..4 {
            let mut found = vec![];
            for &e in ends {
                let n = &mut self.nodes[e];
                n.depth = n.frame.and(Some(Depth::default()));
            }
            for i in (0..self.nodes.len()).rev() {
                let Node { step, next, depth: None, frame: Some(_), .. } = self.nodes[i] else { continue };
                let after = next.iter().find_map(|&s| self.nodes.get(s as usize)?.depth);
                if let (Step::By(by), Some(after)) = (step, after) {
                    self.nodes[i].depth = Some(Depth { below: after.below.wrapping_add(by), ..after });
                    found.push(i);
                }
            }
            if found.is_empty() {
                break;
            }
            if !self.forward(found) {
                return self.nodes.iter_mut().for_each(|n| n.depth = None);
            }
        }
    }

    /// Handlers and the cases of a `switch` are reached in ways that do not show here, but with the
    /// frame standing.
    fn behind(&mut self, body: i32) {
        let depth = self.nodes.iter().find_map(|n| n.depth.filter(|d| d.below == body));
        let frame = self.nodes.iter().find_map(|n| n.frame.filter(|f| matches!(f, Frame::Set(_)))).or(Some(Frame::Unset));
        for i in self.roots() {
            let n = &mut self.nodes[i];
            if n.frame.is_none() {
                n.frame = frame;
                n.depth = n.depth.or(depth);
                self.forward(vec![i]);
            }
        }
    }

    /// Carry what is known along every way. False if two of them disagree about the stack.
    fn forward(&mut self, mut open: Vec<usize>) -> bool {
        while let Some(i) = open.pop() {
            let n = &self.nodes[i];
            let depth = match n.step {
                Step::By(by) => n.depth.map(|d| Depth { below: d.below.wrapping_sub(by), ..d }),
                Step::FromFrame(plus) => match n.frame {
                    Some(Frame::Set(Some(at))) => Some(Depth { below: 0i32.wrapping_sub(at).wrapping_sub(plus), aligned: false }),
                    _ => None,
                },
                Step::Align => Some(Depth { below: 0, aligned: true }),
                _ => None,
            };
            let frame = match n.sets {
                // Offsets are from the stack pointer here, which lies `depth` below the return address.
                Some(Frame::Set(Some(up))) => Some(Frame::Set(n.depth.filter(|d| !d.aligned).map(|d| up.wrapping_sub(d.below)))),
                Some(f) => Some(f),
                None => n.frame,
            };
            for s in n.next {
                let Some(to) = self.nodes.get_mut(s as usize) else { continue };
                let mut new = false;
                if to.depth.is_some() && depth.is_some() && to.depth != depth {
                    return false;
                }
                if to.depth.is_none() && depth.is_some() {
                    to.depth = depth;
                    new = true;
                }
                let better = match (to.frame, frame) {
                    (None, Some(_)) => true,
                    (Some(Frame::Set(None)), Some(Frame::Set(Some(_)))) => true,
                    // One way comes here with the caller's value, so it is not to be relied on.
                    (Some(Frame::Set(_)), Some(Frame::Unset)) => true,
                    _ => false,
                };
                if better {
                    to.frame = frame;
                    new = true;
                }
                if new {
                    open.push(s as usize);
                }
            }
        }
        true
    }

    /// Before the instruction at this address, or around it. In a call that is the stack its caller
    /// finds again above the return address.
    pub fn stack(&self, at: u32) -> Option<Stack> {
        let n = self.nodes[..self.nodes.partition_point(|n| n.at <= at)].last()?;
        Some(Stack { depth: n.depth, frame: if let Some(Frame::Set(at)) = n.frame { Some(at) } else { None } })
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        100 + self.nodes.len() * size_of::<Node>()
    }

    /// Whether the function itself puts the argument there that arrives in a register.
    pub fn homed(&self, up: i32) -> bool {
        self.homes.contains(&up)
    }

    /// How far above the return address the frame pointer stands, once it does.
    pub fn frame(&self) -> Option<i32> {
        self.nodes.iter().find_map(|n| if let Some(Frame::Set(Some(at))) = n.frame { Some(at) } else { None })
    }

    /// Whether the function rounds its stack pointer down, so that its variables have no fixed distance
    /// from the return address.
    pub fn aligns(&self) -> bool {
        self.nodes.iter().any(|n| n.step == Step::Align)
    }

    /// The instructions at which control begins with the line that became `pieces`, and whether the
    /// line goes on from one of them to another.
    ///
    /// What can be reached around the line begins it. A piece that is only reached through another is
    /// the rest of that one, with other lines mixed in, unless the line was copied.
    pub fn entries(&self, pieces: &[Range<u32>]) -> (Vec<u32>, bool) {
        let inside: Vec<bool> = self.nodes.iter().map(|n| pieces[..pieces.partition_point(|p| p.start <= n.at)].last().is_some_and(|p| n.at < p.end)).collect();
        // Come to from another line, and from this one further up.
        let (mut outer, mut inner) = (vec![false; self.nodes.len()], vec![false; self.nodes.len()]);
        for (i, n) in self.nodes.iter().enumerate() {
            for to in n.next.iter().filter(|s| **s != NONE).map(|s| *s as usize) {
                outer[to] |= !inside[i];
                inner[to] |= inside[i] && i < to;
            }
        }
        let leaps = (0..inside.len()).find(|&i| inside[i] && self.nodes[i].leaps).unwrap_or(usize::MAX);
        let (mut seen, mut out) = (vec![false; self.nodes.len()], vec![]);
        for root in self.roots() {
            inner[root] |= root > leaps;
            self.flood(root, &mut seen, &mut |i| {
                if inside[i] {
                    out.push(i);
                }
                !inside[i]
            });
        }
        let own: Vec<usize> = (0..inside.len()).filter(|&i| inside[i]).collect();
        out.extend(self.copies(&own, &outer));
        out.sort_unstable();
        out.dedup();
        (out.iter().map(|&i| self.nodes[i].at).collect(), out.iter().any(|&i| inner[i]))
    }

    /// Where the copies of a line begin of which all instructions are given, as when a loop was
    /// unrolled: at places come to from other lines that divide them into parts that do the same.
    fn copies(&self, own: &[usize], outer: &[bool]) -> Vec<usize> {
        let places: Vec<usize> = (1..own.len()).filter(|&i| outer[own[i]]).collect();
        if own.len() > 2048 || places.len() > 64 {
            return vec![];
        }
        let alike = |a: Range<usize>, b: Range<usize>| {
            let mut count: HashMap<Code, i32> = HashMap::new();
            own[a.clone()].iter().for_each(|i| *count.entry(self.nodes[*i].code).or_default() += 1);
            let same = own[b.clone()].iter().filter(|i| count.get_mut(&self.nodes[**i].code).is_some_and(|n| std::mem::replace(n, *n - 1) > 0)).count();
            same * 20 >= (a.len() + b.len()) * 7
        };
        for (n, &first) in places.iter().enumerate() {
            let mut out = vec![first];
            for &next in &places[n + 1..] {
                if alike(0..first, out[out.len() - 1]..next) && alike(0..first, next..own.len().min(next + first)) {
                    out.push(next);
                }
            }
            if alike(0..first, out[out.len() - 1]..own.len()) {
                return out.into_iter().map(|i| own[i]).collect();
            }
        }
        vec![]
    }

    /// The first instruction, and those that nothing here leads to: code behind a jump through a
    /// table, or a handler.
    fn roots(&self) -> Vec<usize> {
        let mut seen = vec![false; self.nodes.len()];
        let mut out = vec![];
        for i in 0..self.nodes.len() {
            if !seen[i] && !self.nodes[i].filler {
                out.push(i);
                self.flood(i, &mut seen, &mut |_| true);
            }
        }
        out
    }

    /// Visit what can be reached from `root`, going on from an instruction while `on` says so.
    fn flood(&self, root: usize, seen: &mut [bool], on: &mut dyn FnMut(usize) -> bool) {
        let mut open = vec![root];
        while let Some(i) = open.pop() {
            if !std::mem::replace(&mut seen[i], true) && on(i) {
                open.extend(self.nodes[i].next.iter().filter(|s| **s != NONE).map(|s| *s as usize));
            }
        }
    }
}

/// What an instruction does to the stack pointer and to the frame pointer.
fn effect(i: &Instruction, ptr: u32, frame: Register, callee: &mut dyn FnMut(u32) -> (Step, Option<Frame>)) -> (Step, Option<Frame>) {
    let (sp, bp) = if ptr == 8 { (Register::RSP, frame) } else { (Register::ESP, frame) };
    let to = if i.op0_kind() == OpKind::Register { i.op0_register() } else { Register::None };
    let from = if i.op1_kind() == OpKind::Register { i.op1_register() } else { Register::None };
    // `[base+disp]` of a `lea`, as far as it is one of the two registers.
    let place = |base: Register| (i.memory_base() == base && i.memory_index() == Register::None).then(|| i.memory_displacement64() as i32);
    let step = match i.mnemonic() {
        Mnemonic::Call if ptr == 8 => Step::By(0),
        Mnemonic::Call if i.op0_kind() == OpKind::NearBranch32 => return callee(i.near_branch32()),
        Mnemonic::Call => Step::Unknown,
        Mnemonic::Leave => Step::FromFrame(ptr as i32),
        Mnemonic::Add if to == sp && i.op1_kind() != OpKind::Register => Step::By(i.immediate(1) as i32),
        Mnemonic::Sub if to == sp && from == Register::None && i.op1_kind() != OpKind::Memory => Step::By(0i32.wrapping_sub(i.immediate(1) as i32)),
        Mnemonic::Sub if to == sp && from.full_register32() == Register::EAX => Step::Alloc,
        Mnemonic::And if to == sp && i.op1_kind() != OpKind::Memory && from == Register::None => Step::Align,
        Mnemonic::Mov if to == sp && from == bp => Step::FromFrame(0),
        Mnemonic::Lea if to == sp => match (place(sp), place(bp)) {
            (Some(by), _) => Step::By(by),
            (_, Some(by)) => Step::FromFrame(by),
            _ => Step::Unknown,
        },
        Mnemonic::Xchg if to == sp || from == sp => Step::Unknown,
        Mnemonic::Cmp | Mnemonic::Test => Step::By(0),
        Mnemonic::Push | Mnemonic::Pop if to != sp || i.mnemonic() == Mnemonic::Push => Step::By(i.stack_pointer_increment()),
        _ if to == sp => Step::Unknown,
        _ => Step::By(i.stack_pointer_increment()),
    };
    let sets = match i.mnemonic() {
        Mnemonic::Leave if bp != Register::None => Some(Frame::Unset),
        _ if to != bp || bp == Register::None => None,
        Mnemonic::Push | Mnemonic::Cmp | Mnemonic::Test => None,
        Mnemonic::Pop => Some(Frame::Unset),
        Mnemonic::Mov if from == sp => Some(Frame::Set(Some(0))),
        Mnemonic::Lea => Some(Frame::Set(place(sp))),
        _ => Some(Frame::Set(None)),
    };
    (step, sets)
}

/// What a call to x86 code does to the stack: callees may remove their arguments, and helpers of
/// the compiler build or drop a whole frame for their caller.
fn callee(mut at: u32, ptr: u32, frame: Register, read: &dyn Fn(Range<u32>) -> Vec<u8>) -> (Step, Option<Frame>) {
    const UNKNOWN: (Step, Option<Frame>) = (Step::Unknown, None);
    for _ in 0..2 {
        let code = read(at..at.saturating_add(4096));
        let (mut wild, mut alloc, mut push, mut sets) = (false, false, false, None);
        for i in Decoder::with_ip(ptr * 8, &code, at as u64, DecoderOptions::NONE).into_iter() {
            match i.flow_control() {
                FlowControl::Return if alloc => return (Step::Alloc, None),
                FlowControl::Return if wild || push => return (Step::Unknown, sets),
                FlowControl::Return => return (Step::By(i.stack_pointer_increment() - ptr as i32), None),
                FlowControl::UnconditionalBranch if i.ip32() == at => {
                    at = i.near_branch32();
                    break;
                }
                FlowControl::IndirectBranch | FlowControl::Interrupt | FlowControl::Exception => return UNKNOWN,
                _ => {}
            }
            let (step, set) = effect(&i, ptr, frame, &mut |_| (Step::By(0), None));
            alloc |= i.mnemonic() == Mnemonic::Xchg && step == Step::Unknown;
            wild |= step == Step::Alloc;
            push = i.mnemonic() == Mnemonic::Push;
            sets = set.or(sets);
        }
    }
    UNKNOWN
}
