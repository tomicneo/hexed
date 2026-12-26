//! C text for machine code, by Ghidra's decompiler.
//!
//! It works in a process of its own, which is hexed.exe again, started with `HELPER`: what it reads
//! is hostile, and only a process can be stopped at any moment, held to so much memory, and lost to
//! a stack overflow without harm. What it needs to know of the image it asks for through `Context`,
//! while it works. See `LICENSE` and `NOTICE` beside this file for what was taken and from where.
use super::{
    graph::{Way, Ways},
    image::Arch,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range, time::Duration};

mod boxes;
mod catches;
mod engine;
mod flow;
mod guesses;
mod habit;
mod helper;
mod host;
mod infer;
mod known;
mod print;
mod runtime;
mod signs;
mod statements;
mod wire;

pub use flow::{Flow, Kept};
pub use guesses::Guesses;
pub use habit::Habit;
pub use helper::serve;
pub use host::{Decompiler, HELPER};
pub use known::Known;
pub use statements::Statements;

/// To be shown wherever hexed names what it is made of; the licence asks for it.
pub const NOTICE: &str = include_str!("NOTICE");
pub const LICENSE: &str = include_str!("LICENSE");

/// What the decompiler can ask about an image. It is called on the thread that called
/// `Decompiler::decompile`, while that waits.
pub trait Context {
    fn layout(&self) -> Layout;
    /// Returns how many bytes there were.
    fn bytes(&self, va: u64, out: &mut [u8]) -> usize;
    /// What is at an address, or around it.
    fn thing(&self, va: u64) -> Option<Thing>;
    /// The name of code that is called, though `thing` knows of no function there, and what is known of it.
    fn called(&self, va: u64) -> (String, Function) {
        (format!("sub_{va:X}"), Function::default())
    }
    /// The type of a name used in a `Ty`.
    fn shape(&self, name: &str) -> Option<Shape>;
    fn frame(&self, function: u64) -> Frame;
    /// Where the number at `at` in something of the type `of` leads. With `any` that is somewhere in
    /// an array of them.
    fn lead(&self, of: &str, at: i64, any: bool) -> Option<Lead>;
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Lead {
    /// What is there, to ask on with. Empty for a number that leads nowhere.
    pub to: String,
    /// The same as a type.
    pub ty: Ty,
    /// It has no parts.
    pub plain: bool,
    /// What a variable for it may be called.
    pub name: String,
    /// It counts from the start of the module, and is no address.
    pub module: bool,
    /// Bytes of the number.
    pub size: u32,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Layout {
    /// `None` for one that the decompiler does not know.
    pub cpu: Option<Cpu>,
    /// Calls and types are those of Windows rather than of Linux and the like.
    pub windows: bool,
    /// Memory and whether the program can write there. What it cannot is taken for constant.
    pub sections: Vec<(Range<u64>, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Cpu {
    X86,
    X64,
    Arm,
    Thumb,
    Arm64,
}

impl Cpu {
    pub fn of(arch: Arch, thumb: bool) -> Option<Cpu> {
        Some(match arch {
            Arch::X86 => Cpu::X86,
            Arch::X64 => Cpu::X64,
            Arch::Arm if thumb => Cpu::Thumb,
            Arch::Arm => Cpu::Arm,
            Arch::Arm64 => Cpu::Arm64,
            Arch::Other => return None,
        })
    }

    fn is_x86(self) -> bool {
        matches!(self, Cpu::X86 | Cpu::X64)
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Thing {
    /// Where it begins.
    pub va: u64,
    pub name: String,
    pub is: Is,
    /// Others may change it at any time, so each time the code reads or writes it counts.
    pub volatile: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Is {
    Function(Function),
    /// A pointer that Windows fills in with the address of the function.
    Import(Function),
    /// The type if it is known, otherwise as large as what the code takes from there.
    Data(Option<Ty>),
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Function {
    pub proto: Option<Proto>,
    /// Never comes back, like `ExitProcess`.
    pub ends: bool,
    /// Where `proto` does not say it.
    pub habit: Option<Habit>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Proto {
    pub ret: Ty,
    pub params: Vec<(String, Ty)>,
    /// Takes further arguments, like `printf`.
    pub more: bool,
    /// In 32-bit code. `None` if not known.
    pub call: Option<Call>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Call {
    Cdecl,
    Stdcall,
    /// The first argument is in ecx. In 64-bit code it comes before the place for what is returned.
    Thiscall,
    /// The first two are in ecx and edx, if they fit.
    Fastcall,
}

/// A type as far as code cares.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub enum Ty {
    #[default]
    Void,
    /// So many bytes that nothing is known about.
    Bytes(u8),
    Int(u8),
    Uint(u8),
    Bool,
    /// 1, 2 or 4 bytes.
    Char(u8),
    /// 4, 8 or 10 bytes.
    Float(u8),
    /// Of a function.
    Code,
    Named(String),
    Pointer(Box<Ty>),
    Array(Box<Ty>, u32),
}

impl Ty {
    pub fn to(self) -> Ty {
        Ty::Pointer(Box::new(self))
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Shape {
    /// In the order of their offsets.
    Struct { size: u32, fields: Vec<Member> },
    Union { size: u32, fields: Vec<Member> },
    Enum { size: u32, values: Vec<(String, u64)> },
    Alias(Ty),
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Member {
    pub name: String,
    pub ty: Ty,
    pub offset: u32,
    /// First bit and width.
    pub bits: Option<(u8, u8)>,
}

/// What is known about the inside of a function.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Frame {
    pub proto: Option<Proto>,
    pub vars: Vec<Local>,
    /// Comments, and the instructions they belong to.
    pub notes: Vec<(u64, String)>,
    /// What it seems to take where `proto` does not say.
    pub guess: Option<Proto>,
    pub habit: Option<Habit>,
    /// What indirect calls were seen to call.
    pub calls: Vec<(u64, Proto)>,
    /// Instructions that go to memory at so many bytes from a register, which leads to this type.
    pub bases: Vec<(u64, i64, String)>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Local {
    pub storage: Storage,
    pub name: String,
    /// `None` keeps what the decompiler finds out.
    pub ty: Option<Ty>,
}

/// Where a variable is kept. That of a `Variable` in a `Local` names or types that variable.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Storage {
    /// From the stack pointer at the function's entry, where the return address is on x86.
    Stack(i32),
    /// Its name in capitals, and where it is first set. 0 for a parameter.
    Register(String, u64),
    /// An address, for global variables.
    Memory(u64),
    /// A value between instructions, recognised by what is done with it, and where.
    Passing(u64, u64),
}

/// Whether a register is one for whole numbers and addresses.
pub fn is_general(register: &str) -> bool {
    !["XMM", "YMM", "ST"].iter().any(|r| register.starts_with(r))
}

impl Storage {
    /// The same in code that lies `by` further on.
    pub fn moved(self, by: u64) -> Self {
        match self {
            Storage::Register(r, from) if from != 0 => Storage::Register(r, from.wrapping_add(by)),
            Storage::Memory(at) => Storage::Memory(at.wrapping_add(by)),
            Storage::Passing(hash, from) => Storage::Passing(hash, from.wrapping_add(by)),
            other => other,
        }
    }
}

/// Where a function has to stop at the latest.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub time: Duration,
    /// Of the helper, in bytes.
    pub memory: usize,
    pub instructions: u32,
    /// Lines are broken where they get longer than so many characters.
    pub columns: u32,
    /// `Pseudo::boxes` is wanted.
    pub boxes: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self { time: Duration::from_secs(20), memory: 1 << 30, instructions: 20_000, columns: 100, boxes: false }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Pseudo {
    pub text: String,
    /// One for each token, in the order of the text. What is between them is white space.
    pub marks: Vec<Mark>,
    pub variables: Vec<Variable>,
    /// Instructions that seem to use a field of a struct, that, and where the field is.
    pub fields: Vec<(u64, String, u32)>,
    /// The register that the function leaves its result in, in capitals.
    pub returns: Option<String>,
    /// The function once more as blocks, or a sentence that says why there are none.
    #[serde(default)]
    pub boxes: Option<Result<Boxes, String>>,
}

/// The statements of a function by the blocks that the decompiler works with, before it makes loops and
/// branches of C out of them. What leads where is said by `Block::out`, and not in the text.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Boxes {
    /// The head of the function, and each block, with an empty line between them.
    pub text: String,
    /// As in `Pseudo`. They mean the same variables.
    pub marks: Vec<Mark>,
    /// In the order of the text. The first one has the head of the function too.
    pub blocks: Vec<Block>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug, Default)]
pub struct Block {
    /// Its lines, counted from 1. There is always one.
    pub lines: Range<u32>,
    pub out: Vec<(usize, Way)>,
    /// The instruction that jumps where the condition at the end holds, and goes on below where it does not.
    pub jump: Option<u64>,
}

impl Ways for [Block] {
    fn count(&self) -> usize {
        self.len()
    }

    fn first(&self) -> usize {
        0
    }

    fn out(&self, block: usize) -> &[(usize, Way)] {
        &self[block].out
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Mark {
    /// Bytes of the text.
    pub range: Range<u32>,
    pub kind: Kind,
    /// The instruction it stands for.
    pub at: Option<u64>,
    pub means: Means,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Kind {
    Keyword,
    Type,
    Function,
    Variable,
    Parameter,
    Global,
    Field,
    Constant,
    Label,
    Comment,
    /// Operators, brackets and the like.
    Sign,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub enum Means {
    Nothing,
    /// Index into `Pseudo::variables`.
    Variable(u32),
    /// Name of the struct or union, and where in it.
    Field(String, u32),
    /// Its address.
    Function(u64),
    Global(u64),
    /// As far as it fits into 64 bits.
    Constant(u64),
    Type(String),
    Label(u64),
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Variable {
    pub name: String,
    /// In C.
    pub ty: String,
    /// `None` where it is kept in several pieces.
    pub storage: Option<Storage>,
    /// Name and type are what the code looks like, and nobody said so.
    pub guess: bool,
}

impl Pseudo {
    /// The mark at a byte of the text.
    pub fn mark(&self, at: usize) -> Option<&Mark> {
        let m = self.marks.get(self.marks.partition_point(|m| m.range.end as usize <= at))?;
        (m.range.start as usize <= at).then_some(m)
    }

    /// For each address the lines that stand for it, counted from 0: what to mark at a breakpoint
    /// or where the program stands. An address that is missing belongs with the one before.
    pub fn lines(&self) -> BTreeMap<u64, Vec<u32>> {
        let mut out: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        let (mut line, mut done) = (0, 0);
        for m in &self.marks {
            line += self.text[done..m.range.start as usize].matches('\n').count() as u32;
            done = m.range.start as usize;
            if let Some(at) = m.at {
                let lines = out.entry(at).or_default();
                if lines.last() != Some(&line) {
                    lines.push(line);
                }
            }
        }
        out
    }
}
