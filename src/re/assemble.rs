//! One line of assembly to bytes, as the listing writes it and as people type it.
//!
//! There is no list of rules here. The operands are read, every form the instruction has is tried
//! with them, and only what decodes to the same line again counts. The shortest wins.
use super::{
    disasm::{self, formatter},
    image::{Arch, Image, SymbolKind},
};
use crate::core::ask::Mistake;
use iced_x86::{Code, Decoder, DecoderOptions, Encoder, FormatMnemonicOptions, Formatter, Instruction, Mnemonic, OpCodeOperandKind as K, OpKind, Register, RoundingControl};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock},
};

/// `names` finds the address of a symbol. Bare numbers are hexadecimal.
pub fn line(text: &str, ip: u64, bits: u32, names: &dyn Fn(&str) -> Option<u64>) -> Result<Vec<u8>, Mistake> {
    typed(text, ip, bits, &[], &|n, _| names(n).into_iter().collect())
}

/// `text` in place of `old`, the code at `ip`. A name of the old line means what it meant there, even
/// if it looks like a number or others have it too. In [ ] the pointer to an imported function is
/// meant, elsewhere the function.
pub fn again(text: &str, old: &[u8], ip: u64, arch: Arch, image: Option<&Arc<Image>>) -> Result<Vec<u8>, Mistake> {
    if !arch.is_x86() {
        return Err(Mistake { at: 0..text.len(), text: format!("Only x86 and x64 code can be rewritten, and this is {}", arch.label()) });
    }
    let bits = disasm::bitness(arch);
    let i = Decoder::with_ip(bits, old, ip, DecoderOptions::NONE).decode();
    let mut now = String::new();
    formatter(image.map(|i| Box::new(disasm::Names(i.clone())) as _)).format(&i, &mut now);
    // What nobody changed stays as it is, also where there is a shorter way to write it.
    if text.trim() == now {
        return Ok(old[..i.len()].to_vec());
    }
    let numbers = (0..i.op_count()).filter_map(|k| i.try_immediate(k).ok()).chain([i.near_branch_target(), i.memory_displacement64()]);
    let own: Vec<_> = numbers.flat_map(|v| [v, v as u32 as u64]).filter_map(|v| Some((image?.name_at(v)?, v))).collect();
    typed(text, ip, bits, &own, &|n, inside| image.map_or(vec![], |i| places(i, n, inside)))
}

/// Where a name may lead. The listing also names functions that are no symbols, such as `sub_1000`.
fn places(image: &Image, name: &str, inside: bool) -> Vec<u64> {
    let find = |same: &dyn Fn(&str) -> bool| {
        let symbols = || image.symbols.iter().filter(|s| s.va != 0 && same(&s.name));
        let slots: Vec<u64> = symbols().filter(|s| s.kind == SymbolKind::Import).map(|s| s.va).collect();
        if inside && !slots.is_empty() {
            return slots[..1].to_vec();
        }
        let all = image.names.iter().filter(|n| same(&n.1)).map(|n| n.0).chain(symbols().map(|s| s.va)).filter(|va| !slots.contains(va));
        // Code or data, whichever fits better.
        let mut all: Vec<_> = all.map(|va| (image.section_of(va).is_some_and(|s| s.exec) == inside, va)).collect();
        all.sort_unstable();
        all.dedup();
        all.iter().filter(|a| a.0 == all[0].0).map(|a| a.1).collect()
    };
    let mut all = find(&|n| n == name);
    if all.is_empty() {
        all = find(&|n| n.eq_ignore_ascii_case(name));
    }
    if all.is_empty() {
        all.extend(image.sections.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| s.va));
    }
    all
}

/// Finds what a name stands for, which can be more than one place. The flag: it is written in [ ].
type Names<'a> = &'a dyn Fn(&str, bool) -> Vec<u64>;

fn typed(text: &str, ip: u64, bits: u32, own: &[(&str, u64)], names: Names) -> Result<Vec<u8>, Mistake> {
    let all = 0..text.trim_end().len();
    let mistake = |at: &Range<usize>, text: String| Err(Mistake { at: at.clone(), text });
    let mut want = Reader { text, ip, names: Some(names), whole: whole(text, own) }.line()?;
    if want.mnemonic == "db" && want.prefixes.is_empty() && !want.operands.is_empty() {
        let byte = |(o, at): &(Operand, Range<usize>)| match o {
            Operand::Number(n @ 0..=0xFF) => Ok(*n as u8),
            _ => Err(Mistake { at: at.clone(), text: "This is not a byte, which goes from 0 to FF".into() }),
        };
        return want.operands.iter().map(byte).collect();
    }
    if bits == 32 && let Some((r, at)) = want.registers().find(|r| wide(r.0)) {
        return mistake(at, format!("{} is a register of 64-bit code, and this is 32-bit code", format!("{r:?}").to_lowercase()));
    }
    let forms = &FORMS[(bits == 64) as usize];
    if !forms.contains_key(&want.mnemonic) {
        want.settle();
    }
    want.fill_in(bits);
    let Some(forms) = forms.get(&want.mnemonic).filter(|_| matches!(bits, 32 | 64)) else {
        return mistake(&want.at, format!("There is no instruction called {} here", &text[want.at.clone()]));
    };
    match find(&want, forms, ip, bits) {
        Found::Bytes(b) => return Ok(b),
        Found::Unsized(at) => return mistake(&at, "Write byte, word, dword or qword before the [, to say how much of the memory is meant".into()),
        Found::Nothing => {}
    }
    // See which operand is in the way.
    for i in 0..want.operands.len() {
        let mut other = want.clone();
        let (o, at) = &mut other.operands[i];
        let why = match o {
            Operand::Number(n) if want.branches() => {
                *n = ip as i128;
                "This is too far away to be reached from here"
            }
            Operand::Number(n) => {
                *n = 1;
                "This number is too large for it"
            }
            Operand::Memory(m) if m.base == Register::None && m.index == Register::None => {
                m.by = ip;
                "This is too far away to be reached from here. Put the address into a register first"
            }
            Operand::Memory(m) if m.size.is_some() => {
                m.size = None;
                "This size of memory does not go with the rest"
            }
            _ => continue,
        };
        let at = at.clone();
        if !matches!(find(&other, forms, ip, bits), Found::Nothing) {
            return mistake(&at, why.into());
        }
    }
    let name = &want.mnemonic;
    let Some(start) = want.operands.iter().map(|o| o.1.start).min() else {
        let one = forms.iter().any(|f| f.0.op_code().op_count() == 1);
        return mistake(&all, format!("{name} needs {}", if one { "an operand" } else { "operands" }));
    };
    let end = want.operands.iter().map(|o| o.1.end).max().unwrap_or(all.end);
    mistake(&(start..end), format!("{name} does not take these operands"))
}

/// Whether only 64-bit code has it.
fn wide(r: Register) -> bool {
    r.size() == 8 && r.is_gpr() || matches!(r, Register::SPL | Register::BPL | Register::SIL | Register::DIL) || (r.is_gpr() || r.is_vector_register()) && r.full_register().number() > 7
}

/// One form of an instruction, and the number in it that its name stands for, as in `cmpeqps`.
type Form = (Code, Option<u8>);

/// By what the listing calls them, in 32 and in 64-bit code.
static FORMS: LazyLock<[HashMap<String, Vec<Form>>; 2]> = LazyLock::new(|| {
    [32, 64].map(|bits| {
        let mut out: HashMap<String, Vec<Form>> = HashMap::new();
        let mut fmt = formatter(None);
        for code in Code::values().filter(|c| c.op_code().is_instruction() && c.op_code().is_available_in_mode(bits)) {
            let mut i = Instruction::default();
            i.set_code(code);
            let kinds = code.op_code().op_kinds();
            for (k, kind) in kinds.iter().enumerate() {
                hide(&mut i, k as u32, *kind, bits);
            }
            let mut name = |i: &Instruction| {
                let mut s = String::new();
                fmt.format_mnemonic_options(i, &mut s, FormatMnemonicOptions::NO_PREFIXES);
                s
            };
            let plain = |n: &str| n.split(' ').next() == Some(&*format!("{:?}", code.mnemonic()).to_lowercase());
            let first = name(&i);
            if kinds.last() == Some(&K::imm8) && !plain(&first) {
                let mut own = None;
                for n in 0..=u8::MAX {
                    i.set_immediate8(n);
                    let s = name(&i);
                    if plain(&s) {
                        own = Some(s);
                    } else {
                        out.entry(s).or_default().push((code, Some(n)));
                    }
                }
                if let Some(s) = own {
                    out.entry(s).or_default().push((code, None));
                }
            } else {
                out.entry(first).or_default().push((code, None));
            }
        }
        out
    })
});

/// Registers by every name they have.
static REGISTERS: LazyLock<HashMap<String, Register>> = LazyLock::new(|| {
    let mut fmt = formatter(None);
    let all = || Register::values().filter(|r| *r != Register::None);
    let mut out: HashMap<String, Register> = all().map(|r| (format!("{r:?}").to_lowercase(), r)).collect();
    out.extend(all().map(|r| (fmt.format_register(r).to_lowercase(), r)));
    out.insert("st".into(), Register::ST0);
    out
});

const SIZES: [(&str, u16); 10] = [("byte", 1), ("word", 2), ("dword", 4), ("fword", 6), ("qword", 8), ("tbyte", 10), ("xmmword", 16), ("oword", 16), ("ymmword", 32), ("zmmword", 64)];

const PREFIXES: [&str; 23] = [
    "lock", "rep", "repe", "repz", "repne", "repnz", "bnd", "notrack", "xacquire", "xrelease", "hint-taken", "hint-not-taken", "data16", "data32", "data64", "addr16", "addr32", "addr64", "es", "cs", "ss", "ds", "fs",
];

#[derive(Clone, PartialEq, Debug)]
enum Operand {
    Register(Register),
    Number(i128),
    Memory(Memory),
}

#[derive(Clone, PartialEq, Debug)]
struct Memory {
    size: Option<u16>,
    segment: Register,
    base: Register,
    index: Register,
    /// 0 when it is not written, which counts as 1.
    scale: u32,
    by: u64,
}

impl Memory {
    fn at(base: Register) -> Self {
        Self { size: None, segment: Register::None, base, index: Register::None, scale: 0, by: 0 }
    }
}

/// A line that has been read.
#[derive(Clone, PartialEq, Debug)]
struct Line {
    prefixes: Vec<String>,
    mnemonic: String,
    /// Where the mnemonic stands.
    at: Range<usize>,
    short: bool,
    operands: Vec<(Operand, Range<usize>)>,
    /// What stands in braces: `k1`, `z`, `rn-sae`, `1to8`.
    marks: Vec<String>,
}

impl Line {
    fn branches(&self) -> bool {
        self.mnemonic.starts_with('j') || self.mnemonic.starts_with("call") || self.mnemonic.starts_with("loop") || self.mnemonic == "xbegin"
    }

    fn registers(&self) -> impl Iterator<Item = (Register, &Range<usize>)> {
        let of = |o: &Operand| match o {
            Operand::Register(r) => [*r, Register::None],
            Operand::Number(_) => [Register::None; 2],
            Operand::Memory(m) => [m.base, m.index],
        };
        self.operands.iter().flat_map(move |(o, at)| of(o).map(|r| (r, at)))
    }

    /// What can be written in more than one way becomes what the listing writes: `movsb` alone, and
    /// `movs byte ptr [rdi], byte ptr [rsi]`, for `movsb [rdi], [rsi]`.
    fn fill_in(&mut self, bits: u32) {
        match (&*self.mnemonic, &self.operands[..]) {
            // These two do not care about the order.
            ("test" | "xchg", [(Operand::Register(_), _), (Operand::Memory(_), _)]) => self.operands.swap(0, 1),
            ("imul", [(Operand::Register(a), _), (Operand::Register(b), _), _]) if a == b => drop(self.operands.remove(1)),
            _ => {}
        }
        let size = self.operands.iter().find_map(|o| if let Operand::Memory(m) = &o.0 { m.size } else { None });
        let ends = [("b", 1), ("w", 2), ("d", 4), ("q", 8)];
        if let ("movs" | "cmps" | "stos" | "scas" | "lods", Some(end)) = (&*self.mnemonic, ends.iter().find(|e| Some(e.1) == size)) {
            self.mnemonic += end.0;
        }
        if !self.operands.is_empty() {
            return;
        }
        let (si, di) = if bits == 64 { (Register::RSI, Register::RDI) } else { (Register::ESI, Register::EDI) };
        let regs: &[Register] = match self.mnemonic.strip_suffix(['b', 'w', 'd', 'q']) {
            Some("movs") => &[di, si],
            Some("cmps") => &[si, di],
            Some("stos" | "scas") => &[di],
            Some("lods") => &[si],
            _ => return,
        };
        self.operands = regs.iter().map(|&base| (Operand::Memory(Memory::at(base)), self.at.clone())).collect();
    }

    /// Other names that people use.
    fn settle(&mut self) {
        let m = self.mnemonic.as_str();
        let other = |cc: &str| {
            Some(match cc {
                "z" => "e",
                "nz" => "ne",
                "c" | "nae" => "b",
                "nc" | "nb" => "ae",
                "na" => "be",
                "nbe" => "a",
                "pe" => "p",
                "po" => "np",
                "nge" => "l",
                "nl" => "ge",
                "ng" => "le",
                "nle" => "g",
                _ => return None,
            })
        };
        let known = [("sal", "shl"), ("retn", "ret"), ("retf", "ret far"), ("ud2a", "ud2"), ("xlat", "xlatb"), ("xlatb", "xlat"), ("movabs", "mov"), ("fwait", "wait"), ("wait", "fwait"), ("loopz", "loope"), ("loopnz", "loopne"), ("jrcxz", "jecxz")];
        if let Some(k) = known.iter().find(|k| k.0 == m) {
            self.mnemonic = k.1.into();
        } else if let Some((head, cc)) = ["set", "cmov", "j"].iter().find_map(|h| Some((h, other(m.strip_prefix(h)?)?))) {
            self.mnemonic = format!("{head}{cc}");
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    ip: u64,
    /// `None` for lines the formatter wrote, where there are only numbers.
    names: Option<Names<'a>>,
    /// What counts as one thing, whatever signs are in it, and its value.
    whole: Vec<(Range<usize>, u64)>,
}

/// Where these names stand in a line, and characters such as `'A'`.
fn whole(text: &str, own: &[(&str, u64)]) -> Vec<(Range<usize>, u64)> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "_$?@:~`'".contains(c));
    let mut out = vec![];
    for (name, va) in own {
        for (at, _) in text.match_indices(name) {
            let end = at + name.len();
            // Not as a part of a longer one.
            let before = word(text[..at].chars().next_back()) && word(name.chars().next());
            if !before && !(word(name.chars().next_back()) && word(text[end..].chars().next())) {
                out.push((at..end, *va));
            }
        }
    }
    for (at, _) in text.match_indices('\'').filter(|(at, _)| !word(text[..*at].chars().next_back())) {
        let mut next = text[at + 1..].chars();
        if let (Some(c), Some('\'')) = (next.next(), next.next()) {
            out.push((at..at + 2 + c.len_utf8(), c.into()));
        }
    }
    out
}

impl Reader<'_> {
    /// The signs from here to there, without those of what counts as one thing.
    fn signs(&self, at: &Range<usize>) -> impl DoubleEndedIterator<Item = (usize, char)> {
        let start = at.start;
        self.text[at.clone()].char_indices().map(move |(i, c)| (i + start, c)).filter(|(i, _)| !self.whole.iter().any(|w| w.0.contains(i)))
    }

    fn trim(&self, at: Range<usize>) -> Range<usize> {
        let t = &self.text[at.clone()];
        let start = at.start + t.len() - t.trim_start().len();
        start..start + t.trim().len()
    }

    fn line(&self) -> Result<Line, Mistake> {
        let mut out = Line { prefixes: vec![], mnemonic: String::new(), at: 0..0, short: false, operands: vec![], marks: vec![] };
        // What follows a semicolon is a comment. Names of Rust have some in brackets.
        let mut depth = 0;
        let end = self.signs(&(0..self.text.len())).find(|(_, c)| {
            depth += "[({<".contains(*c) as i32 - "])}>".contains(*c) as i32;
            *c == ';' && depth <= 0
        });
        let mut rest = self.trim(0..end.map_or(self.text.len(), |e| e.0));
        while !rest.is_empty() {
            let t = &self.text[rest.clone()];
            let n = t.find(char::is_whitespace).unwrap_or(t.len());
            let at = rest.start..rest.start + n;
            let word = t[..n].to_lowercase();
            rest = self.trim(at.end..rest.end);
            if PREFIXES.contains(&&*word) && !rest.is_empty() {
                out.prefixes.push(match &*word {
                    "repe" | "repz" => "rep".into(),
                    "repnz" => "repne".into(),
                    _ => word,
                });
                continue;
            }
            (out.mnemonic, out.at) = (word, at);
            break;
        }
        if out.mnemonic.is_empty() {
            return Err(Mistake { at: 0..self.text.len(), text: "Write an instruction, such as mov eax, 1".into() });
        }
        out.prefixes.sort();
        // `far` belongs to the name, `short` to the distance.
        for word in ["far", "short", "near"] {
            let t = &self.text[rest.clone()];
            let Some((head, tail)) = t.split_at_checked(word.len()) else { continue };
            // `ret far` ends there.
            if head.eq_ignore_ascii_case(word) && (tail.starts_with(char::is_whitespace) || tail.is_empty() && out.mnemonic == "ret") {
                rest = self.trim(rest.start + word.len()..rest.end);
                match word {
                    "far" => out.mnemonic += " far",
                    "short" => out.short = true,
                    _ => {}
                }
            }
        }
        if rest.is_empty() {
            return Ok(out);
        }
        // Names of C++ have commas and brackets in them.
        if out.branches() {
            let to = match self.name(&rest, false)? {
                Some(va) => Some(Operand::Number(va.into())),
                // An imported function is called through its pointer.
                None => self.name(&rest, true)?.map(|va| Operand::Memory(Memory { by: va, ..Memory::at(Register::None) })),
            };
            if let Some(to) = to {
                out.operands.push((to, rest));
                return Ok(out);
            }
        }
        let (mut depth, mut start) = (0, rest.start);
        for (i, c) in self.signs(&rest).chain([(rest.end, ',')]) {
            depth += "[({<".contains(c) as i32 - "])}>".contains(c) as i32;
            if c == ',' && (depth <= 0 || i == rest.end) {
                let mut at = self.trim(start..i);
                while let Some((open, mark)) = self.mark(&at) {
                    out.marks.push(mark);
                    at = self.trim(at.start..open);
                }
                if at.is_empty() {
                    return Err(Mistake { at: start..i, text: "An operand is missing here".into() });
                }
                let operand = self.operand(at.clone()).map_err(|m| self.two(&at).unwrap_or(m))?;
                out.operands.push((operand, at));
                start = i + 1;
            }
        }
        out.marks.sort();
        Ok(out)
    }

    /// `{k1}` at the end, and where it begins. Names of C++ end in braces too, with more in them.
    fn mark(&self, at: &Range<usize>) -> Option<(usize, String)> {
        self.signs(at).next_back().filter(|c| c.1 == '}')?;
        let open = at.start + self.text[at.clone()].rfind('{')?;
        let mark = self.text[open + 1..at.end - 1].trim().to_lowercase();
        mark.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-').then_some((open, mark))
    }

    /// Two operands without a comma between them.
    fn two(&self, at: &Range<usize>) -> Option<Mistake> {
        self.signs(at).filter(|c| c.1.is_whitespace()).find_map(|(i, _)| {
            let (a, b) = (self.trim(at.start..i), self.trim(i..at.end));
            let (left, right) = (&self.text[a.clone()], &self.text[b.clone()]);
            let sum = left.ends_with(['+', '-', '*']) || right.starts_with(['+', '-', '*']);
            (!sum && self.operand(a).is_ok() && self.operand(b).is_ok()).then(|| Mistake { at: at.clone(), text: format!("A comma is missing between {left} and {right}") })
        })
    }

    /// What a name means: as it stands, or without its quotes.
    fn name(&self, at: &Range<usize>, inside: bool) -> Result<Option<u64>, Mistake> {
        if let Some(w) = self.whole.iter().find(|w| w.0 == *at) {
            return Ok(Some(w.1));
        }
        let (Some(names), text) = (self.names, &self.text[at.clone()]) else { return Ok(None) };
        let plain = text.is_empty() || number(text).is_some() || REGISTERS.contains_key(&text.to_lowercase());
        let mut found = if plain { vec![] } else { names(text, inside) };
        if let Some(t) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).filter(|_| found.is_empty()) {
            found = names(t, inside);
        }
        match found[..] {
            [] => Ok(None),
            [va] => Ok(Some(va)),
            _ => Err(Mistake { at: at.clone(), text: format!("{} places are called {text} here. Write the address of the one you mean", found.len()) }),
        }
    }

    fn operand(&self, at: Range<usize>) -> Result<Operand, Mistake> {
        let text = &self.text[at.clone()];
        let lower = text.to_ascii_lowercase();
        let own = self.whole.iter().any(|w| w.0 == at);
        if let Some(r) = REGISTERS.get(&lower).filter(|_| !own) {
            return Ok(Operand::Register(*r));
        }
        let offset = lower.starts_with("offset ");
        let open = self.signs(&at).find(|c| c.1 == '[').map(|c| c.0 - at.start);
        let Some(open) = open.filter(|_| !offset && self.signs(&at).next_back() == Some((at.end - 1, ']'))) else {
            let sum = self.sum(self.trim(at.start + if offset { 7 } else { 0 }..at.end), false)?;
            return match sum {
                Sum { registers, by } if registers.is_empty() => Ok(Operand::Number(by)),
                _ => Err(Mistake { at, text: "Registers are added only inside of [ ], as in lea".into() }),
            };
        };
        let mut m = Memory::at(Register::None);
        for word in lower[..open].split([' ', ':', '\t']).filter(|w| !matches!(*w, "" | "ptr" | "bcst")) {
            if let Some(s) = SIZES.iter().find(|s| s.0 == word) {
                m.size = Some(s.1);
            } else if let Some(n) = word.strip_prefix("fpuenv").or_else(|| word.strip_prefix("fpustate")).and_then(|n| n.parse().ok()) {
                m.size = Some(n);
            } else if let Some(r) = REGISTERS.get(word).filter(|r| r.is_segment_register()) {
                m.segment = *r;
            } else {
                return Err(Mistake { at: at.start..at.start + open, text: format!("{word} is not a size. Write byte, word, dword or qword") });
            }
        }
        let inside = at.start + open + 1..at.end - 1;
        let sum = self.sum(inside.clone(), true)?;
        let wrong = |text: &str| Err(Mistake { at: inside.clone(), text: text.into() });
        for (r, scale) in sum.registers {
            // What is written first is the base, unless it cannot be one.
            if m.base == Register::None && scale == 0 && !r.is_vector_register() {
                m.base = r;
            } else if m.index == Register::None {
                (m.index, m.scale) = (r, scale);
            } else {
                return wrong("An address has at most two registers in it");
            }
        }
        if matches!(m.index, Register::RSP | Register::ESP) && m.scale < 2 {
            std::mem::swap(&mut m.base, &mut m.index);
        }
        if !matches!(m.scale, 0 | 1 | 2 | 4 | 8) {
            return wrong("A register can be multiplied by 1, 2, 4 or 8");
        }
        if sum.by > u64::MAX as i128 || sum.by < i64::MIN as i128 {
            return wrong("This is larger than an address");
        }
        m.by = sum.by as u64;
        // What it would use anyway needs no prefix.
        let own = if matches!(m.base, Register::RSP | Register::ESP | Register::RBP | Register::EBP | Register::BP) { Register::SS } else { Register::DS };
        if m.segment == own {
            m.segment = Register::None;
        }
        Ok(Operand::Memory(m))
    }

    /// Numbers, names and registers with `+`, `-` and `*` between them.
    fn sum(&self, at: Range<usize>, inside: bool) -> Result<Sum, Mistake> {
        let mut out = Sum { registers: vec![], by: 0 };
        // Names of C++ have all kinds of signs in them.
        if let Some(va) = self.name(&at, inside)? {
            out.by = va.into();
            return Ok(out);
        }
        let (mut start, mut minus, mut quoted) = (at.start, false, false);
        for (i, c) in self.signs(&at).chain([(at.end, '+')]) {
            quoted ^= c == '"';
            if !matches!(c, '+' | '-') || quoted && i < at.end {
                continue;
            }
            let term = self.trim(start..i);
            if term.is_empty() && i < at.end {
                // A sign of its own.
                minus ^= c == '-';
                start = i + 1;
                continue;
            }
            let t = &self.text[term.clone()];
            let own = self.name(&term, inside)?;
            let (one, times) = match t.split_once('*').filter(|_| own.is_none()) {
                Some((a, b)) if number(a).is_some() => (b.trim(), number(a.trim())),
                Some((a, b)) => (a.trim(), number(b.trim())),
                None => (t, Some(0)),
            };
            let Some(times) = times else { return Err(Mistake { at: term, text: "A register can be multiplied by 1, 2, 4 or 8".into() }) };
            let value = own.map(Into::into).or_else(|| if one == "$" { Some(self.ip.into()) } else { number(one) });
            if let Some(r) = REGISTERS.get(&one.to_lowercase()).filter(|_| own.is_none()) {
                if minus {
                    return Err(Mistake { at: term, text: "A register can only be added".into() });
                }
                out.registers.push((*r, u32::try_from(times).unwrap_or(u32::MAX)));
            } else if let Some(v) = value {
                out.by += v * times.max(1) * if minus { -1 } else { 1 };
            } else {
                let text = match one {
                    "" => "Something is missing here".into(),
                    _ if !inside && self.name(&term, true)?.is_some() => format!("{one} is imported. Write [{one}] for the place that holds its address"),
                    _ => format!("There is nothing called {one} here"),
                };
                return Err(Mistake { at: term, text });
            }
            minus = c == '-';
            start = i + 1;
        }
        Ok(out)
    }
}

struct Sum {
    registers: Vec<(Register, u32)>,
    by: i128,
}

/// As in questions: hexadecimal unless it says otherwise.
fn number(s: &str) -> Option<i128> {
    let s = s.trim();
    if let Some(d) = s.strip_prefix("0n").or(s.strip_prefix('#')) {
        return d.parse::<u64>().ok().map(Into::into);
    }
    let h = s.strip_prefix("0x").or(s.strip_prefix("0X")).unwrap_or(s);
    let h = h.strip_suffix(['h', 'H']).unwrap_or(h);
    // Without signs, which `from_str_radix` would take.
    if h.starts_with(['+', '-']) { None } else { u64::from_str_radix(&h.replace(['_', '`'], ""), 16).ok().map(Into::into) }
}

enum Found {
    Bytes(Vec<u8>),
    /// It would fit if one knew how much memory this operand means.
    Unsized(Range<usize>),
    Nothing,
}

fn find(want: &Line, forms: &[Form], ip: u64, bits: u32) -> Found {
    let mut best: Option<Vec<u8>> = None;
    let mut unsized_at = None;
    let mut fmt = formatter(None);
    for &(code, said) in forms {
        for i in build(want, code, said, bits) {
            let mut encoder = Encoder::new(bits);
            if encoder.encode(&i, ip).is_err() {
                continue;
            }
            let bytes = encoder.take_buffer();
            if best.as_ref().is_some_and(|b| b.len() <= bytes.len()) {
                continue;
            }
            let back = Decoder::with_ip(bits, &bytes, ip, DecoderOptions::NONE).decode();
            let mut text = String::new();
            fmt.format(&back, &mut text);
            let Ok(got) = (Reader { text: &text, ip, names: None, whole: vec![] }).line() else { continue };
            match same(want, &got, &back, bits) {
                Some(None) => best = Some(bytes),
                Some(at) => unsized_at = at,
                None => {}
            }
        }
    }
    match (best, unsized_at) {
        (Some(b), _) => Found::Bytes(b),
        (None, Some(at)) => Found::Unsized(at),
        _ => Found::Nothing,
    }
}

/// Whether the line that came back is the one that was asked for. If only a size was left open, where.
fn same(want: &Line, got: &Line, back: &Instruction, bits: u32) -> Option<Option<Range<usize>>> {
    if want.mnemonic != got.mnemonic || want.prefixes != got.prefixes || want.marks != got.marks || want.short && !got.short {
        return None;
    }
    let (a, b) = if want.mnemonic.starts_with('f') { spare(&want.mnemonic, &want.operands, &got.operands) } else { (want.operands.iter().collect(), got.operands.iter().collect()) };
    if a.len() != b.len() {
        return None;
    }
    let mut open = None;
    for ((a, at), (b, _)) in a.into_iter().zip(b) {
        let fits = match (a, b) {
            (Operand::Register(a), Operand::Register(b)) => a == b,
            // A negative number comes back as large as the operand.
            (Operand::Number(a), Operand::Number(b)) => a == b || *a < 0 && [8, 16, 32, 64].iter().any(|w| *a >= -(1i128 << (w - 1)) && a & ((1i128 << w) - 1) == *b),
            (Operand::Memory(a), Operand::Memory(b)) => {
                let wide = if a.base == Register::None && a.index == Register::None { bits / 8 } else { [a.base, a.index].iter().filter(|r| r.is_gpr()).map(|r| r.size() as u32).max().unwrap_or(bits / 8) };
                let mask = u64::MAX >> (64 - 8 * wide);
                let actual = back.memory_size().size() as u16;
                if a.size.is_some_and(|s| s != actual && actual != 0) {
                    return None;
                }
                // What leads somewhere is as wide as an address, unless it says otherwise.
                let pointer = (want.branches() || matches!(&*want.mnemonic, "push" | "pop")) && actual as u32 * 8 == bits;
                if a.size.is_none() && b.size.is_some() && !pointer {
                    open = Some(at.clone());
                }
                let scale = |m: &Memory| m.scale.max(1);
                (a.segment, a.base, a.index, a.by & mask) == (b.segment, b.base, b.index, b.by & mask) && scale(a) == scale(b)
            }
            _ => false,
        };
        if !fits {
            return None;
        }
    }
    Some(open)
}

type Operands<'a> = Vec<&'a (Operand, Range<usize>)>;

/// The listing writes `fld st, dword ptr [eax]` and `fxch st, st(1)`, everybody else `fld dword ptr [eax]`
/// and `fxch`. What only one of them has goes, if it could be nothing else.
fn spare<'a>(mnemonic: &str, want: &'a [(Operand, Range<usize>)], got: &'a [(Operand, Range<usize>)]) -> (Operands<'a>, Operands<'a>) {
    let (mut a, mut b): (Operands, Operands) = (want.iter().collect(), got.iter().collect());
    let without = |all: &mut Operands, r| {
        if let Some(i) = all.iter().position(|o| o.0 == Operand::Register(r)) {
            all.remove(i);
        }
    };
    // `fadd` alone is `faddp` to some and `fadd st, st(1)` to others, so it is neither.
    if (a.is_empty() || b.is_empty()) && matches!(mnemonic, "fxch" | "fcom" | "fcomp" | "fucom" | "fucomp" | "faddp" | "fmulp" | "fsubp" | "fsubrp" | "fdivp" | "fdivrp") {
        without(&mut a, Register::ST1);
        without(&mut b, Register::ST1);
    }
    if a.len() < b.len() {
        without(&mut b, Register::ST0);
    } else if a.len() > b.len() {
        without(&mut a, Register::ST0);
    }
    (a, b)
}

/// What the instruction uses without saying so.
fn hide(i: &mut Instruction, k: u32, kind: K, bits: u32) {
    let wide = bits == 64;
    let string = |i: &mut Instruction, a, b| i.set_op_kind(k, if wide { a } else { b });
    let r = match kind {
        K::es => Register::ES,
        K::cs => Register::CS,
        K::ss => Register::SS,
        K::ds => Register::DS,
        K::fs => Register::FS,
        K::gs => Register::GS,
        K::al => Register::AL,
        K::cl => Register::CL,
        K::ax => Register::AX,
        K::dx => Register::DX,
        K::eax => Register::EAX,
        K::rax => Register::RAX,
        K::st0 => Register::ST0,
        K::sti_opcode => Register::ST1,
        K::seg_rSI => return string(i, OpKind::MemorySegRSI, OpKind::MemorySegESI),
        K::es_rDI => return string(i, OpKind::MemoryESRDI, OpKind::MemoryESEDI),
        K::seg_rDI => return string(i, OpKind::MemorySegRDI, OpKind::MemorySegEDI),
        K::seg_rBX_al => {
            i.set_op_kind(k, OpKind::Memory);
            i.set_memory_base(if wide { Register::RBX } else { Register::EBX });
            i.set_memory_index(Register::AL);
            return;
        }
        K::imm8_const_1 => {
            i.set_op_kind(k, OpKind::Immediate8);
            i.set_immediate8(1);
            return;
        }
        _ => return,
    };
    i.set_op_register(k, r);
}

/// The instruction with these operands, once for every way to write its address.
fn build(want: &Line, code: Code, said: Option<u8>, bits: u32) -> Vec<Instruction> {
    let mut i = Instruction::default();
    i.set_code(code);
    let mut left = want.operands.iter().map(|o| &o.0).peekable();
    let mut memory = None;
    let kinds = code.op_code().op_kinds();
    for (n, kind) in kinds.iter().enumerate() {
        let k = n as u32;
        // `imul eax, 5` is written for `imul eax, eax, 5`.
        if n == 1 && kinds.len() == 3 && code.mnemonic() == Mnemonic::Imul && want.operands.len() == 2 && let Operand::Register(r) = want.operands[0].0 {
            i.set_op_kind(1, OpKind::Register);
            i.set_op_register(1, r);
            continue;
        }
        // `fld st, st(1)` names one that the form does not have.
        if left.len() > kinds.len() - n && matches!(left.peek(), Some(Operand::Register(Register::ST0))) {
            left.next();
        }
        // A mask that is written like an operand.
        if left.len() > kinds.len() - n && n > 0 && let Some(Operand::Register(r)) = left.peek() && r.is_k() {
            i.set_op_mask(*r);
            left.next();
        }
        let Some(o) = left.peek() else {
            match said {
                Some(v) if n + 1 == kinds.len() => {
                    i.set_op_kind(k, OpKind::Immediate8);
                    i.set_immediate8(v);
                }
                _ => hide(&mut i, k, *kind, bits),
            }
            continue;
        };
        let taken = match o {
            Operand::Register(r) => {
                // The listing writes the half that counts.
                let r = if matches!(kind, K::r32_or_mem | K::r32_reg) && r.is_gpr16() { &r.full_register32() } else { r };
                let fits = (*kind != K::st0 || *r == Register::ST0) && immediate(*kind).is_none() && !matches!(kind, K::mem | K::seg_rSI | K::es_rDI | K::seg_rDI | K::seg_rBX_al | K::mem_offs);
                if fits {
                    i.set_op_kind(k, OpKind::Register);
                    i.set_op_register(k, *r);
                }
                fits
            }
            Operand::Number(v) => match immediate(*kind) {
                Some(OpKind::FarBranch16 | OpKind::FarBranch32) => {
                    let wide = *kind == K::farbr4_2;
                    i.set_op_kind(k, if wide { OpKind::FarBranch32 } else { OpKind::FarBranch16 });
                    if wide { i.set_far_branch32(*v as u32) } else { i.set_far_branch16(*v as u16) }
                    left.next();
                    let Some(Operand::Number(selector)) = left.peek() else { return vec![] };
                    i.set_far_branch_selector(*selector as u16);
                    true
                }
                Some(to) => {
                    let to = if to == OpKind::NearBranch64 && bits == 32 { OpKind::NearBranch32 } else { to };
                    i.set_op_kind(k, to);
                    match to {
                        OpKind::NearBranch16 => i.set_near_branch16(*v as u16),
                        OpKind::NearBranch32 => i.set_near_branch32(*v as u32),
                        OpKind::NearBranch64 => i.set_near_branch64(*v as u64),
                        OpKind::Immediate8_2nd => i.set_immediate8_2nd(*v as u8),
                        _ if n > 0 && i.op_kind(k - 1) == OpKind::Immediate8 || n > 0 && i.op_kind(k - 1) == OpKind::Immediate16 => {
                            i.set_op_kind(k, OpKind::Immediate8_2nd);
                            i.set_immediate8_2nd(*v as u8);
                        }
                        OpKind::Immediate8 => i.set_immediate8(*v as u8),
                        OpKind::Immediate16 => i.set_immediate16(*v as u16),
                        OpKind::Immediate8to16 => i.set_immediate8to16(*v as i16),
                        OpKind::Immediate32 => i.set_immediate32(*v as u32),
                        OpKind::Immediate8to32 => i.set_immediate8to32(*v as i32),
                        OpKind::Immediate64 => i.set_immediate64(*v as u64),
                        OpKind::Immediate8to64 => i.set_immediate8to64(*v as i64),
                        _ => i.set_immediate32to64(*v as i64),
                    }
                    true
                }
                None => false,
            },
            // The accumulator is not written: `lodsb [rsi]`.
            Operand::Memory(_) if matches!(kind, K::al | K::ax | K::eax | K::rax | K::st0) => false,
            Operand::Memory(m) => {
                let string = |sizes: [OpKind; 3]| match m.base.size() {
                    2 => sizes[0],
                    4 => sizes[1],
                    _ => sizes[2],
                };
                match kind {
                    K::seg_rBX_al => hide(&mut i, k, *kind, bits),
                    K::seg_rSI => i.set_op_kind(k, string([OpKind::MemorySegSI, OpKind::MemorySegESI, OpKind::MemorySegRSI])),
                    K::es_rDI => i.set_op_kind(k, string([OpKind::MemoryESDI, OpKind::MemoryESEDI, OpKind::MemoryESRDI])),
                    K::seg_rDI => i.set_op_kind(k, string([OpKind::MemorySegDI, OpKind::MemorySegEDI, OpKind::MemorySegRDI])),
                    _ => {
                        i.set_op_kind(k, OpKind::Memory);
                        memory = Some((m, *kind == K::mem_offs));
                    }
                }
                // In `cmpsb fs:[esi], es:[edi]` only the first one can be chosen.
                if m.segment != Register::None && !(matches!(kind, K::es_rDI) && i.has_segment_prefix()) {
                    i.set_segment_prefix(m.segment);
                }
                true
            }
        };
        if taken {
            left.next();
        } else {
            hide(&mut i, k, *kind, bits);
        }
    }
    if left.next().is_some_and(|o| *o != Operand::Register(Register::ST0)) {
        return vec![];
    }
    for p in &want.prefixes {
        match p.as_str() {
            "lock" => i.set_has_lock_prefix(true),
            "rep" => i.set_has_repe_prefix(true),
            "repne" | "bnd" => i.set_has_repne_prefix(true),
            "xacquire" => i.set_has_xacquire_prefix(true),
            "xrelease" => i.set_has_xrelease_prefix(true),
            "notrack" | "hint-taken" => i.set_segment_prefix(Register::DS),
            "hint-not-taken" => i.set_segment_prefix(Register::CS),
            _ => {}
        }
    }
    for m in &want.marks {
        match m.as_str() {
            "z" => i.set_zeroing_masking(true),
            "sae" => i.set_suppress_all_exceptions(true),
            "rn-sae" => i.set_rounding_control(RoundingControl::RoundToNearest),
            "rd-sae" => i.set_rounding_control(RoundingControl::RoundDown),
            "ru-sae" => i.set_rounding_control(RoundingControl::RoundUp),
            "rz-sae" => i.set_rounding_control(RoundingControl::RoundTowardZero),
            m if m.starts_with("1to") => i.set_is_broadcast(true),
            m => match REGISTERS.get(m) {
                Some(r) if r.is_k() => i.set_op_mask(*r),
                _ => return vec![],
            },
        }
    }
    let Some((m, offset)) = memory else { return vec![i] };
    let with = |base, size, by| {
        let mut i = i;
        i.set_memory_base(base);
        i.set_memory_index(m.index);
        i.set_memory_index_scale(m.scale.max(1));
        i.set_memory_displ_size(size);
        i.set_memory_displacement64(by);
        i
    };
    let near = m.by as i8 as i64 as u64 == m.by || m.by as i8 as i32 as u32 as u64 == m.by;
    let mut out = vec![];
    if m.base == Register::None && (m.index == Register::None || offset) {
        // By its distance, by itself, and the form of `mov` that holds all of it.
        if bits == 64 && !offset {
            out.push(with(Register::RIP, 8, m.by));
        }
        // 8 stands for the usual width of an address there, with 4 bytes the upper half is 0.
        out.extend((bits == 64).then(|| with(Register::None, 8, m.by)));
        out.push(with(Register::None, 4, m.by));
        return out;
    }
    let full = [m.base, m.index].iter().filter(|r| r.is_gpr()).map(|r| r.size() as u32).max().unwrap_or(4);
    if m.by == 0 && m.base != Register::None {
        out.push(with(m.base, 0, 0));
    }
    if near || full == 2 && m.by as i8 as i16 as u16 as u64 == m.by {
        out.push(with(m.base, 1, m.by));
    }
    out.push(with(m.base, full, m.by));
    if !near {
        // Forms of AVX-512 count a short distance in larger steps.
        out.push(with(m.base, 1, m.by));
    }
    out
}

/// How a number is held by an operand that can only be one.
fn immediate(kind: K) -> Option<OpKind> {
    Some(match kind {
        K::imm8 | K::imm8_const_1 | K::imm4_m2z => OpKind::Immediate8,
        K::imm8sex16 => OpKind::Immediate8to16,
        K::imm8sex32 => OpKind::Immediate8to32,
        K::imm8sex64 => OpKind::Immediate8to64,
        K::imm16 => OpKind::Immediate16,
        K::imm32 => OpKind::Immediate32,
        K::imm32sex64 => OpKind::Immediate32to64,
        K::imm64 => OpKind::Immediate64,
        K::br16_1 | K::br16_2 => OpKind::NearBranch16,
        K::br32_1 | K::br32_4 => OpKind::NearBranch32,
        K::br64_1 | K::br64_4 | K::xbegin_2 | K::xbegin_4 => OpKind::NearBranch64,
        K::farbr2_2 => OpKind::FarBranch16,
        K::farbr4_2 => OpKind::FarBranch32,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: u64 = 0x1_4000_1000;

    fn names(n: &str) -> Option<u64> {
        match n {
            "check" => Some(0x1_4000_2000),
            "Player::hit<int, char>(int, int)" => Some(0x1_4000_3000),
            "g_health" => Some(0x1_4000_8010),
            "add" => Some(0x1_4000_4000),
            _ => None,
        }
    }

    fn at(text: &str, bits: u32) -> Result<String, String> {
        let hex = |b: Vec<u8>| b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
        line(text, IP, bits, &names).map(hex).map_err(|m| format!("{} | {}", &text[m.at], m.text))
    }

    #[test]
    fn as_people_type() {
        for (text, bytes) in [
            ("mov eax, 1", "B8 01 00 00 00"),
            ("MOV EAX,10", "B8 10 00 00 00"),
            ("mov eax, 0n16", "B8 10 00 00 00"),
            ("mov eax, 10h", "B8 10 00 00 00"),
            ("  xor   eax , eax ", "31 C0"),
            ("add rax, -1", "48 83 C0 FF"),
            ("mov al, -1", "B0 FF"),
            ("mov eax, [rcx+rdx*4-8]", "8B 44 91 F8"),
            ("mov eax, [8 + rcx]", "8B 41 08"),
            ("mov dword [rbx+18], 1F4", "C7 43 18 F4 01 00 00"),
            ("mov dword ptr [rbx+18h], 0x1F4", "C7 43 18 F4 01 00 00"),
            ("nop", "90"),
            ("ret", "C3"),
            ("retn 8", "C2 08 00"),
            ("int3", "CC"),
            ("jz 140001010", "74 0E"),
            ("jnz short 140001010", "75 0E"),
            ("jmp 140002000", "E9 FB 0F 00 00"),
            ("jmp check", "E9 FB 0F 00 00"),
            ("call check", "E8 FB 0F 00 00"),
            ("call Player::hit<int, char>(int, int)", "E8 FB 1F 00 00"),
            ("call \"add\"", "E8 FB 2F 00 00"),
            ("call rax", "FF D0"),
            ("call [rax+8]", "FF 50 08"),
            ("mov eax, [g_health]", "8B 05 0A 70 00 00"),
            ("mov eax, [g_health+4]", "8B 05 0E 70 00 00"),
            ("lea rcx, [g_health]", "48 8D 0D 09 70 00 00"),
            ("mov rcx, g_health", "48 B9 10 80 00 40 01 00 00 00"),
            ("mov rcx, offset g_health", "48 B9 10 80 00 40 01 00 00 00"),
            ("mov rax, gs:[60]", "65 48 8B 04 25 60 00 00 00"),
            ("rep movsb", "F3 A4"),
            ("stosd", "AB"),
            ("repe cmpsb", "F3 A6"),
            ("lock cmpxchg [rcx], edx", "F0 0F B1 11"),
            ("sal eax, 4", "C1 E0 04"),
            ("cmovz eax, ecx", "0F 44 C1"),
            ("setnz al", "0F 95 C0"),
            ("movsd xmm0, [rax]", "F2 0F 10 00"),
            ("movaps xmm1, xmm2", "0F 28 CA"),
            ("cmpeqps xmm1, xmm2", "0F C2 CA 00"),
            ("vaddps zmm1{k2}{z}, zmm3, [rax]{1to16}", "62 F1 64 DA 58 08"),
            ("push 0", "6A 00"),
            ("push [rax]", "FF 30"),
            ("mov ds:[rax], ecx", "89 08"),
            // The register written twice, and the operands in the other order.
            ("imul eax, eax, C", "6B C0 0C"),
            ("imul rax, rax, 10", "48 6B C0 10"),
            ("imul ecx, ecx, 1000", "69 C9 00 10 00 00"),
            ("imul eax, ecx, C", "6B C1 0C"),
            ("test eax, [rcx]", "85 01"),
            ("xchg eax, [rcx]", "87 01"),
            // Characters, also those that mean something elsewhere.
            ("mov al, 'A'", "B0 41"),
            ("cmp al, ','", "3C 2C"),
            ("cmp al, ';' ; a semicolon", "3C 3B"),
            ("cmp byte ptr [rcx+1], '+'", "80 79 01 2B"),
            ("jmp $", "EB FE"),
            ("jmp $+5", "EB 03"),
            ("mov eax, 1;", "B8 01 00 00 00"),
            ("nop;", "90"),
            ("db 90", "90"),
            ("db 0x0F, 5, 'A'", "0F 05 41"),
        ] {
            assert_eq!(at(text, 64).as_deref(), Ok(bytes), "{text}");
        }
        for (text, bytes) in [("push offset 401000", "68 00 10 40 00"), ("mov eax, fs:[30]", "64 A1 30 00 00 00"), ("inc eax", "40"), ("jmp far 401000, 33", "EA 00 10 40 00 33 00")] {
            assert_eq!(at(text, 32).as_deref(), Ok(bytes), "{text}");
        }
    }

    /// `st` is left out where nothing else can be meant.
    #[test]
    fn floating_point_of_older_programs() {
        for (bits, r) in [(64, "rax"), (32, "eax")] {
            for (text, bytes) in [
                ("fld dword ptr [R]", "D9 00"), ("fld qword ptr [R+8]", "DD 40 08"), ("fst dword ptr [R]", "D9 10"), ("fstp dword ptr [R]", "D9 18"), ("fstp qword ptr [R]", "DD 18"),
                ("fadd dword ptr [R]", "D8 00"), ("fmul dword ptr [R]", "D8 08"), ("fsub qword ptr [R]", "DC 20"), ("fdiv dword ptr [R]", "D8 30"), ("fcomp dword ptr [R]", "D8 18"), ("fild dword ptr [R]", "DB 00"),
                ("fistp dword ptr [R]", "DB 18"), ("fistp qword ptr [R]", "DF 38"), ("fldcw word ptr [R]", "D9 28"), ("fnstsw ax", "DF E0"),
                ("fstp st(0)", "DD D8"), ("fstp st(1)", "DD D9"), ("fld st(1)", "D9 C1"), ("fxch st(1)", "D9 C9"), ("fxch st(2)", "D9 CA"), ("fxch", "D9 C9"), ("faddp", "DE C1"), ("faddp st(1), st", "DE C1"), ("fmulp st(2), st", "DE CA"),
                // Of these two only one leaves its result in `st(1)`.
                ("fadd st, st(1)", "D8 C1"), ("fadd st(1), st", "DC C1"), ("fucomip st(1)", "DF E9"), ("fcomi st, st(1)", "DB F1"), ("fchs", "D9 E0"),
                // As the listing writes them.
                ("fld st, dword ptr [R]", "D9 00"), ("fstp st(1), st", "DD D9"),
            ] {
                assert_eq!(at(&text.replace('R', r), bits).as_deref(), Ok(bytes), "{text}");
            }
        }
        // Half of all tools take the first of these for `faddp`.
        assert_eq!(at("fadd", 32), Err("fadd | fadd needs an operand".into()));
        assert_eq!(at("fld", 32), Err("fld | fld needs an operand".into()));
        assert_eq!(at("fld [eax]", 32), Err("[eax] | Write byte, word, dword or qword before the [, to say how much of the memory is meant".into()));
    }

    /// What the names of a line mean when it is written anew.
    #[test]
    fn names_in_place_of_an_instruction() {
        let symbol = |name: &str, va, kind| crate::re::image::Symbol { name: name.into(), va, kind, ..Default::default() };
        let (code, data) = (0x1_4000_1000, 0x1_4000_8000);
        let section = |va, exec| crate::re::image::Section { name: if exec { ".text" } else { ".data" }.into(), va, vsize: 0x4000, exec, ..Default::default() };
        let (plain, import) = (SymbolKind::Symbol, SymbolKind::Import);
        let all = vec![
            symbol("A::operator+=", code + 0x10, plain), symbol("A::operator+=", code + 0x20, plain), symbol("Sleep", code + 0x30, plain), symbol("sub_140001040", code + 0x40, plain), symbol("`A::f'::`2'::x[3], y", code + 0x50, plain),
            symbol("Sleep", data, import), symbol("Beep", data + 8, import), symbol("e", data + 0x10, plain), symbol("\"__int16\"", data + 0x18, plain), symbol("A::`vftable'{for `B'}", data + 0x20, plain), symbol("<[u8; 4]>::max - 1", data + 0x28, plain),
        ];
        let image = Arc::new(Image::live(Arch::X64, 0x1_4000_0000, None, vec![section(code, true), section(data, false)], all));
        let write = |line: &str| line_at(line, 0);
        fn line_at(text: &str, by: u64) -> Vec<u8> {
            line(text, 0x1_4000_1000 + by, 64, &|_| None).unwrap()
        }
        let again = |text: &str, old: &str| super::again(text, &write(old), code, Arch::X64, Some(&image)).map_err(|m| format!("{} | {}", &text[m.at], m.text));
        // The line has names where the numbers were. Something else in it changes, or only a space.
        for (old, text, new) in [
            ("call 140001020", "call  A::operator+=", "call 140001020"), ("call 140001010", "jmp A::operator+=", "jmp 140001010"), ("mov rcx, [140008010]", "mov rdx, [e]", "mov rdx, [140008010]"),
            ("lea rax, [140008018]", "lea rcx, [\"__int16\"]", "lea rcx, [140008018]"), ("call qword ptr [140008000]", "jmp qword ptr [Sleep]", "jmp qword ptr [140008000]"), ("call 140001050", "jmp `A::f'::`2'::x[3], y", "jmp 140001050"),
            ("mov rcx, 140008020", "mov rdx, offset A::`vftable'{for `B'}", "mov rdx, 140008020"), ("mov rcx, 140001050", "mov rdx, `A::f'::`2'::x[3], y", "mov rdx, 140001050"), ("cmp dword ptr [140008028], 5", "cmp dword ptr [<[u8; 4]>::max - 1], 6 ; six", "cmp dword ptr [140008028], 6"),
            // Names that were not there: the import in brackets, its code elsewhere, and an import that has none.
            ("nop", "call [Sleep]", "call qword ptr [140008000]"), ("nop", "call Sleep", "call 140001030"), ("nop", "call Beep", "call qword ptr [140008008]"), ("nop", "call sub_140001040", "call 140001040"), ("nop", "mov rcx, [e]", "mov rcx, [E]"), ("nop", "lea rcx, [\"e\"]", "lea rcx, [140008010]"),
        ] {
            assert_eq!(again(text, old), Ok(write(new)), "{text}");
        }
        assert_eq!(again("call A::operator+=", "nop"), Err("A::operator+= | 2 places are called A::operator+= here. Write the address of the one you mean".into()));
        assert_eq!(again("mov rcx, Beep", "nop"), Err("Beep | Beep is imported. Write [Beep] for the place that holds its address".into()));
        // Nothing changes: also what could be shorter stays.
        assert_eq!(super::again(" mov eax, 1 ", &[0xC7, 0xC0, 1, 0, 0, 0], code, Arch::X64, None), Ok(vec![0xC7, 0xC0, 1, 0, 0, 0]));
        assert!(super::again("nop", &[0x1F, 0x20, 0x03, 0xD5], code, Arch::Arm64, None).unwrap_err().text.contains("ARM64"));
    }

    #[test]
    fn mistakes_say_where_and_what() {
        for (text, said) in [
            ("", " | Write an instruction, such as mov eax, 1"),
            ("frob eax", "frob | There is no instruction called frob here"),
            ("mov [rcx], 1", "[rcx] | Write byte, word, dword or qword before the [, to say how much of the memory is meant"),
            ("inc [rcx]", "[rcx] | Write byte, word, dword or qword before the [, to say how much of the memory is meant"),
            ("mov al, 100", "100 | This number is too large for it"),
            ("jmp nowhere", "nowhere | There is nothing called nowhere here"),
            ("jmp short check", "check | This is too far away to be reached from here"),
            ("jmp 7FF600000000", "7FF600000000 | This is too far away to be reached from here"),
            ("mov ecx, [7FF600000000]", "[7FF600000000] | This is too far away to be reached from here. Put the address into a register first"),
            ("mov eax, dl", "eax, dl | mov does not take these operands"),
            ("mov eax,", " | An operand is missing here"),
            ("mov eax, qword ptr [rcx]", "qword ptr [rcx] | This size of memory does not go with the rest"),
            ("mov eax, [rcx+rdx+rsi]", "rcx+rdx+rsi | An address has at most two registers in it"),
            ("mov eax, [rcx*3]", "rcx*3 | A register can be multiplied by 1, 2, 4 or 8"),
            ("mov eax, rcx+8", "rcx+8 | Registers are added only inside of [ ], as in lea"),
            ("mov eax, [rcx-rdx]", "rdx | A register can only be added"),
            ("mov eax, big ptr [rcx]", "big ptr  | big is not a size. Write byte, word, dword or qword"),
            ("jmp", "jmp | jmp needs an operand"),
            ("mov", "mov | mov needs operands"),
            ("mov eax 1", "eax 1 | A comma is missing between eax and 1"),
            ("xor eax eax", "eax eax | A comma is missing between eax and eax"),
            ("mov dword ptr [rcx] 1", "dword ptr [rcx] 1 | A comma is missing between dword ptr [rcx] and 1"),
            ("mov eax, rcx + 8", "rcx + 8 | Registers are added only inside of [ ], as in lea"),
            ("mov eax ebxx", "eax ebxx | There is nothing called eax ebxx here"),
            ("db 100", "100 | This is not a byte, which goes from 0 to FF"),
        ] {
            assert_eq!(at(text, 64), Err(said.into()), "{text}");
        }
        assert_eq!(at("sub rsp, 28", 32), Err("rsp | rsp is a register of 64-bit code, and this is 32-bit code".into()));
        assert_eq!(at("mov eax, [ecx+r9*4]", 32), Err("[ecx+r9*4] | r9 is a register of 64-bit code, and this is 32-bit code".into()));
    }
}
