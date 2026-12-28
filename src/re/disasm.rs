//! Disassembly into coloured tokens with resolved targets and string comments.
use super::image::{Arch, Image};
use crate::core::buffer::Snapshot;
use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Formatter, FormatterOutput, FormatterTextKind, Instruction, IntelFormatter, OpKind, SymbolResolver, SymbolResult,
};
use std::sync::Arc;
use yaxpeax_arch::{Decoder as _, U8Reader};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Mnemonic,
    Register,
    Number,
    Name,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Next,
    Jump,
    Cond,
    Call,
    Ret,
    Invalid,
}

#[derive(Clone, Debug)]
pub struct Insn {
    pub offset: u64,
    /// Equals the file offset when the file has no address mapping.
    pub va: u64,
    pub len: u64,
    pub flow: Flow,
    pub tokens: Vec<(Tok, String)>,
    /// Code or data address this instruction refers to.
    pub target: Option<u64>,
    /// Name of this address, shown as a heading above it.
    pub label: Option<String>,
    pub comment: Option<String>,
}

impl Insn {
    pub fn text(&self) -> String {
        self.tokens.iter().map(|t| t.1.as_str()).collect()
    }
}

/// What to disassemble as when the file does not say.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub arch: Arch,
    pub thumb: bool,
}

pub(super) struct Names(pub Arc<Image>);

impl SymbolResolver for Names {
    fn symbol(&mut self, _: &Instruction, _: u32, _: Option<u32>, address: u64, _: u32) -> Option<SymbolResult<'_>> {
        self.0.name_at(address).map(|n| SymbolResult::with_str(address, n))
    }
}

#[derive(Default)]
struct Collect(Vec<(Tok, String)>);

impl FormatterOutput for Collect {
    fn write(&mut self, text: &str, kind: FormatterTextKind) {
        use FormatterTextKind as K;
        let t = match kind {
            K::Mnemonic | K::Prefix => Tok::Mnemonic,
            K::Register => Tok::Register,
            K::Number | K::LabelAddress | K::FunctionAddress | K::SelectorValue => Tok::Number,
            K::Label | K::Function | K::Data => Tok::Name,
            _ => Tok::Text,
        };
        match self.0.last_mut() {
            Some(l) if l.0 == t => l.1.push_str(text),
            _ => self.0.push((t, text.into())),
        }
    }
}

pub fn bitness(arch: Arch) -> u32 {
    if arch == Arch::X64 { 64 } else { 32 }
}

/// Address an x86 instruction refers to, if it can be known statically.
pub fn x86_target(i: &Instruction) -> Option<u64> {
    if (0..i.op_count()).any(|k| matches!(i.op_kind(k), OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64)) {
        return Some(i.near_branch_target());
    }
    if i.is_ip_rel_memory_operand() {
        return Some(i.ip_rel_memory_address());
    }
    // 32-bit code addresses globals absolutely.
    if i.memory_base() == iced_x86::Register::None && i.memory_index() == iced_x86::Register::None && i.memory_displacement64() > 0xFFFF {
        return Some(i.memory_displacement64());
    }
    (0..i.op_count()).find(|&k| i.op_kind(k) == OpKind::Immediate32).map(|_| i.immediate32() as u64).filter(|&v| v > 0xFFFF)
}

/// Decode up to `count` instructions starting at file offset `start`.
pub fn disassemble(snap: &Snapshot, image: Option<&Arc<Image>>, mode: Mode, start: u64, count: usize) -> Vec<Insn> {
    let code = snap.slice(start..start + count as u64 * 15);
    let va = image.and_then(|i| i.offset_to_va(start)).unwrap_or(start);
    let mut out = match mode.arch {
        Arch::Arm | Arch::Arm64 => arm(&code, start, va, mode, image, count),
        _ => x86(&code, start, va, mode.arch, image, count),
    };
    if let Some(img) = image {
        for i in &mut out {
            i.label = img.name_at(i.va).map(Into::into);
            let data = i.target.filter(|_| !matches!(i.flow, Flow::Jump | Flow::Cond));
            i.comment = data.and_then(|t| img.va_to_offset(t)).and_then(|o| string_at(snap, o, img.section_at(o).is_some_and(|s| s.exec), SHORT));
        }
    }
    out
}

/// Characters of a text beside an instruction.
const SHORT: usize = 64;

/// A string literal at `offset`, if there plausibly is one, up to `most` characters of it. Among code more is asked of it, since many
/// instructions happen to read as letters.
pub fn string_at(snap: &Snapshot, offset: u64, code: bool, most: usize) -> Option<String> {
    let b = snap.slice(offset..offset + 2 * most as u64);
    let ok = |c: u8| (0x20..0x7F).contains(&c) || matches!(c, b'\n' | b'\t' | b'\r');
    let narrow: String = b.iter().take_while(|&&c| ok(c)).map(|&c| c as char).collect();
    let wide: String = b.chunks_exact(2).take_while(|c| c[1] == 0 && ok(c[0])).map(|c| c[0] as char).collect();
    let s = if wide.len() > narrow.len() { format!("L{:?}", &wide) } else { format!("{:?}", &narrow) };
    let long = narrow.len().max(wide.len());
    let ends = if wide.len() > narrow.len() { b.get(long * 2..long * 2 + 2) == Some(&[0, 0]) } else { b.get(long) == Some(&0) };
    if long < 4 || code && (long < 6 || long < b.len() / 2 && !ends) {
        return None;
    }
    Some(if s.chars().count() > most { s.chars().take(most - 1).chain(['…']).collect() } else { s })
}

/// How instructions are written everywhere. `eval` finds its operands in this text and `assemble`
/// reads it back.
pub fn formatter(names: Option<Box<dyn SymbolResolver>>) -> IntelFormatter {
    let mut fmt = IntelFormatter::with_options(names, None);
    let o = fmt.options_mut();
    o.set_hex_prefix("0x");
    o.set_hex_suffix("");
    o.set_space_after_operand_separator(true);
    o.set_small_hex_numbers_in_decimal(true);
    o.set_branch_leading_zeros(false);
    o.set_show_symbol_address(false);
    o.set_rip_relative_addresses(false);
    fmt
}

fn x86(code: &[u8], start: u64, va: u64, arch: Arch, image: Option<&Arc<Image>>, count: usize) -> Vec<Insn> {
    let mut fmt = formatter(image.map(|i| Box::new(Names(i.clone())) as Box<dyn SymbolResolver>));
    let mut dec = Decoder::with_ip(bitness(arch), code, va, DecoderOptions::NONE);
    let mut out = Vec::with_capacity(count);
    let mut i = Instruction::default();
    while dec.can_decode() && out.len() < count {
        dec.decode_out(&mut i);
        let at = i.ip().wrapping_sub(va);
        let mut c = Collect::default();
        let mut flow = match i.flow_control() {
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => Flow::Jump,
            FlowControl::ConditionalBranch => Flow::Cond,
            FlowControl::Call | FlowControl::IndirectCall => Flow::Call,
            FlowControl::Return => Flow::Ret,
            _ => Flow::Next,
        };
        let mut len = i.len() as u64;
        if i.is_invalid() {
            flow = Flow::Invalid;
            len = 1;
            c.0 = vec![(Tok::Mnemonic, "db ".into()), (Tok::Number, format!("0x{:02X}", code[at as usize]))];
            let _ = dec.set_position(at as usize + 1);
            dec.set_ip(va.wrapping_add(at + 1));
        } else {
            fmt.format(&i, &mut c);
        }
        let target = if flow == Flow::Invalid { None } else { x86_target(&i).filter(|t| flow != Flow::Next || image.is_some_and(|m| m.va_to_offset(*t).is_some() || m.name_at(*t).is_some())) };
        out.push(Insn { offset: start + at, va: va.wrapping_add(at), len, flow, tokens: c.0, target, label: None, comment: None });
    }
    out
}

fn arm(code: &[u8], start: u64, va: u64, mode: Mode, image: Option<&Arc<Image>>, count: usize) -> Vec<Insn> {
    let a64 = yaxpeax_arm::armv8::a64::InstDecoder::default();
    let a32 = yaxpeax_arm::armv7::InstDecoder::default().with_thumb_mode(mode.thumb);
    let mut out = Vec::with_capacity(count);
    let mut at = 0;
    // For pairing `adrp` with the instruction that adds the page offset.
    let mut pages = [None::<u64>; 32];
    while at < code.len() && out.len() < count {
        let mut r = U8Reader::new(&code[at..]);
        let pc = va.wrapping_add(at as u64);
        let (text, len) = if mode.arch == Arch::Arm64 {
            (a64.decode(&mut r).ok().map(|i| i.to_string()), 4)
        } else {
            match a32.decode(&mut r) {
                Ok(i) => {
                    let n = if mode.thumb && !i.wide() { 2 } else { 4 };
                    (Some(i.to_string()), n)
                }
                Err(_) => (None, if mode.thumb { 2 } else { 4 }),
            }
        };
        let len = len.min(code.len() - at);
        let Some(text) = text else {
            let hex: String = code[at..at + len].iter().rev().map(|b| format!("{b:02X}")).collect();
            out.push(insn(start, va, at, len, Flow::Invalid, vec![(Tok::Mnemonic, ".word ".into()), (Tok::Number, format!("0x{hex}"))], None));
            at += len;
            continue;
        };
        let (mn, ops) = text.split_once(' ').unwrap_or((&text, ""));
        let flow = match mn.trim_end_matches(".w") {
            "b" | "br" | "bx" => Flow::Jump,
            "bl" | "blr" | "blx" => Flow::Call,
            "ret" | "retaa" | "retab" | "eret" => Flow::Ret,
            m if m.starts_with("b.") || matches!(m, "cbz" | "cbnz" | "tbz" | "tbnz") => Flow::Cond,
            m if m.len() == 3 && m.starts_with('b') && !matches!(m, "bic" | "bfi" | "bfc" | "bif" | "bit" | "bsl") => Flow::Cond,
            _ => Flow::Next,
        };
        // The library prints pc-relative operands as `$+0x10`; make them absolute.
        let mut target = None;
        let ops = match ops.find('$') {
            Some(p) => {
                let (head, rel) = ops.split_at(p);
                let digits = rel[2..].trim_start_matches("0x");
                let end = digits.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(digits.len());
                let n = u64::from_str_radix(&digits[..end], 16).unwrap_or(0);
                let from = if mn == "adrp" { pc & !0xFFF } else { pc };
                let t = if rel.as_bytes()[1] == b'-' { from.wrapping_sub(n) } else { from.wrapping_add(n) };
                target = Some(t);
                format!("{head}{}{}", image.and_then(|i| i.name_at(t)).map_or(format!("0x{t:X}"), Into::into), &digits[end..])
            }
            None => ops.to_string(),
        };
        if mode.arch == Arch::Arm64 {
            let w = u32::from_le_bytes(code[at..at + len].try_into().unwrap_or_default());
            let (rd, rn) = ((w & 31) as usize, (w >> 5 & 31) as usize);
            if mn == "adrp" {
                pages[rd] = target.take();
            } else if let Some(off) = page_offset(w)
                && let Some(p) = pages[rn]
            {
                target = Some(p + off);
            }
        }
        let mut tokens = vec![(Tok::Mnemonic, if ops.is_empty() { mn.to_string() } else { format!("{mn} ") })];
        tokenize(&ops, image, &mut tokens);
        out.push(insn(start, va, at, len, flow, tokens, target));
        at += len;
    }
    out
}

/// Page offset added by an A64 `add rd, rn, #imm` or `ldr/str [rn, #imm]`.
pub fn page_offset(w: u32) -> Option<u64> {
    let imm = (w >> 10 & 0xFFF) as u64;
    if w & 0xFFC0_0000 == 0x9100_0000 {
        Some(imm)
    } else if w & 0x3B00_0000 == 0x3900_0000 {
        let simd = w >> 26 & 1 == 1;
        let scale = if simd && w >> 30 == 0 && w >> 23 & 1 == 1 { 4 } else { w >> 30 };
        Some(imm << scale)
    } else {
        None
    }
}

fn insn(start: u64, va: u64, at: usize, len: usize, flow: Flow, tokens: Vec<(Tok, String)>, target: Option<u64>) -> Insn {
    Insn { offset: start + at as u64, va: va.wrapping_add(at as u64), len: len as u64, flow, tokens, target, label: None, comment: None }
}

fn tokenize(s: &str, image: Option<&Arc<Image>>, out: &mut Vec<(Tok, String)>) {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '#' | '@' | '?' | '$');
    let mut rest = s;
    while let Some(first) = rest.chars().next() {
        let w = word(first);
        let end = rest.find(|c| word(c) != w).unwrap_or(rest.len());
        let (tok, tail) = rest.split_at(end);
        let b = tok.as_bytes();
        let kind = if !w {
            Tok::Text
        } else if b[0] == b'#' || b[0].is_ascii_digit() {
            Tok::Number
        } else if matches!(tok, "sp" | "lr" | "pc" | "xzr" | "wzr" | "wsp" | "fp" | "ip" | "sl" | "sb") || (b"xwrvqdshb".contains(&b[0]) && b.len() <= 3 && b[1..].iter().all(u8::is_ascii_digit) && b.len() > 1) {
            Tok::Register
        } else if image.is_some() && tok.len() > 3 {
            Tok::Name
        } else {
            Tok::Text
        };
        out.push((kind, tok.into()));
        rest = tail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: &[u8], arch: Arch) -> Vec<Insn> {
        disassemble(&Snapshot::from_vec(code.to_vec()), None, Mode { arch, thumb: false }, 0, 50)
    }

    #[test]
    fn x64_basics() {
        // push rbp; mov rbp,rsp; call +0; je -2; ret
        let v = run(&[0x55, 0x48, 0x89, 0xE5, 0xE8, 0, 0, 0, 0, 0x74, 0xFE, 0xC3], Arch::X64);
        let t: Vec<String> = v.iter().map(Insn::text).collect();
        assert_eq!(t, ["push rbp", "mov rbp, rsp", "call 9", "je short 9", "ret"]);
        assert_eq!(v[2].target, Some(9));
        assert_eq!((v[2].flow, v[3].flow, v[4].flow), (Flow::Call, Flow::Cond, Flow::Ret));
    }

    #[test]
    fn invalid_bytes_resync() {
        let v = run(&[0x06, 0x90, 0xC3], Arch::X64);
        assert_eq!(v[0].flow, Flow::Invalid);
        assert_eq!(v.iter().map(|i| i.offset).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(v[2].text(), "ret");
    }

    #[test]
    fn arm64_targets() {
        // bl +8; b.eq -4; adrp x0,+0x1000; add x0,x0,#0x10; ret
        let words = [0x94000002u32, 0x54FFFFE0, 0xB0000000, 0x91004000, 0xD65F03C0];
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let v = run(&code, Arch::Arm64);
        assert_eq!((v[0].flow, v[0].target), (Flow::Call, Some(8)));
        assert_eq!((v[1].flow, v[1].target), (Flow::Cond, Some(0)));
        assert_eq!(v[3].target, Some(0x1010));
        assert_eq!(v[4].flow, Flow::Ret);
    }

    #[test]
    fn arm32_branch() {
        // bl to +8 (imm 0), bx lr
        let code: Vec<u8> = [0xEB000000u32, 0xE12FFF1E].iter().flat_map(|w| w.to_le_bytes()).collect();
        let v = run(&code, Arch::Arm);
        assert_eq!((v[0].flow, v[0].target), (Flow::Call, Some(8)));
        assert_eq!(v[1].flow, Flow::Jump);
    }

    #[test]
    fn truncated_input_is_fine() {
        for arch in [Arch::X86, Arch::X64, Arch::Arm, Arch::Arm64] {
            for n in 0..9 {
                let v = run(&vec![0xE8; n], arch);
                assert_eq!(v.iter().map(|i| i.len).sum::<u64>(), n as u64, "{arch:?} {n}");
            }
        }
    }
}
