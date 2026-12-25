//! Byte transforms and one-keystroke code patches.
use super::image::Arch;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    Fill,
    Xor,
    And,
    Or,
    Add,
    Sub,
    Not,
    Rol,
    Reverse,
    Swap16,
    Swap32,
}

impl Op {
    pub const ALL: [Op; 11] = [Op::Fill, Op::Xor, Op::And, Op::Or, Op::Add, Op::Sub, Op::Not, Op::Rol, Op::Reverse, Op::Swap16, Op::Swap32];
    pub fn label(self) -> &'static str {
        ["Fill", "XOR", "AND", "OR", "Add", "Subtract", "NOT", "Rotate bits left", "Reverse", "Byte-swap 16", "Byte-swap 32"][self as usize]
    }
    pub fn needs_key(self) -> bool {
        !matches!(self, Op::Not | Op::Reverse | Op::Swap16 | Op::Swap32)
    }
}

/// Apply `op` with a repeating `key`.
pub fn apply(data: &mut [u8], op: Op, key: &[u8]) {
    if op.needs_key() && key.is_empty() {
        return;
    }
    let k = |i: usize| key[i % key.len()];
    match op {
        Op::Reverse => data.reverse(),
        Op::Swap16 => data.chunks_exact_mut(2).for_each(|c| c.reverse()),
        Op::Swap32 => data.chunks_exact_mut(4).for_each(|c| c.reverse()),
        _ => {
            for (i, b) in data.iter_mut().enumerate() {
                *b = match op {
                    Op::Fill => k(i),
                    Op::Xor => *b ^ k(i),
                    Op::And => *b & k(i),
                    Op::Or => *b | k(i),
                    Op::Add => b.wrapping_add(k(i)),
                    Op::Sub => b.wrapping_sub(k(i)),
                    Op::Rol => b.rotate_left(k(i) as u32 & 7),
                    _ => !*b,
                }
            }
        }
    }
}

/// `len` bytes that do nothing, or `None` if the length cannot be encoded.
pub fn nops(arch: Arch, thumb: bool, len: usize) -> Option<Vec<u8>> {
    let unit: &[u8] = match arch {
        Arch::Arm64 => &[0x1F, 0x20, 0x03, 0xD5],
        Arch::Arm if thumb => &[0x00, 0xBF],
        Arch::Arm => &[0x00, 0xF0, 0x20, 0xE3],
        _ => &[0x90],
    };
    (len % unit.len() == 0).then(|| unit.repeat(len / unit.len()))
}

/// Invert the condition of an x86 or A64 conditional branch.
pub fn invert_branch(arch: Arch, code: &[u8]) -> Option<Vec<u8>> {
    let mut v = code.to_vec();
    match (arch, code) {
        (Arch::X86 | Arch::X64, [0x70..=0x7F, ..]) => v[0] ^= 1,
        (Arch::X86 | Arch::X64, [0x0F, 0x80..=0x8F, ..]) => v[1] ^= 1,
        // b.cond, except al/nv
        (Arch::Arm64, [a, _, _, 0x54]) if a & 0x10 == 0 && a & 0xE != 0xE => v[0] ^= 1,
        // cbz/cbnz, tbz/tbnz
        (Arch::Arm64, [_, _, _, b]) if matches!(b & 0x7E, 0x34 | 0x36) => v[3] ^= 1,
        _ => return None,
    }
    Some(v)
}

/// Make a conditional branch always taken.
pub fn force_branch(arch: Arch, code: &[u8]) -> Option<Vec<u8>> {
    let mut v = code.to_vec();
    match (arch, code) {
        (Arch::X86 | Arch::X64, [0x70..=0x7F, _]) => v[0] = 0xEB,
        // Same length: a NOP then `jmp rel32`, whose displacement field stays put.
        (Arch::X86 | Arch::X64, [0x0F, 0x80..=0x8F, _, _, _, _]) => (v[0], v[1]) = (0x90, 0xE9),
        (Arch::Arm64, [a, _, _, 0x54]) if a & 0x10 == 0 => {
            let w = u32::from_le_bytes(code.try_into().ok()?);
            let imm = ((w as i32) << 8 >> 13) as u32 & 0x03FF_FFFF;
            v = (0x1400_0000 | imm).to_le_bytes().to_vec();
        }
        _ => return None,
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::buffer::Snapshot, re::disasm};

    fn dis(arch: Arch, b: &[u8]) -> Vec<(String, Option<u64>)> {
        disasm::disassemble(&Snapshot::from_vec(b.to_vec()), None, disasm::Mode { arch, thumb: false }, 0, 9).into_iter().map(|i| (i.text(), i.target)).collect()
    }

    #[test]
    fn transforms() {
        let mut d = *b"abcd";
        apply(&mut d, Op::Xor, &[1, 2]);
        apply(&mut d, Op::Xor, &[1, 2]);
        assert_eq!(&d, b"abcd");
        apply(&mut d, Op::Swap32, &[]);
        assert_eq!(&d, b"dcba");
        apply(&mut d, Op::Fill, &[0x90]);
        assert_eq!(d, [0x90; 4]);
        apply(&mut d, Op::Rol, &[1]);
        assert_eq!(d, [0x21; 4]);
        apply(&mut d, Op::Add, &[]);
        assert_eq!(d, [0x21; 4]);
    }

    #[test]
    fn x86_branches_keep_their_target() {
        let je = [0x0F, 0x84, 0x10, 0, 0, 0];
        assert_eq!(dis(Arch::X64, &je)[0].1, Some(0x16));
        assert_eq!(dis(Arch::X64, &invert_branch(Arch::X64, &je).unwrap())[0], ("jne 0x16".into(), Some(0x16)));
        let f = dis(Arch::X64, &force_branch(Arch::X64, &je).unwrap());
        assert_eq!((f[0].0.as_str(), f[1].1), ("nop", Some(0x16)));
        assert_eq!(force_branch(Arch::X64, &[0x75, 4]).unwrap(), [0xEB, 4]);
        assert!(invert_branch(Arch::X64, &[0xC3]).is_none());
    }

    #[test]
    fn arm64_branches_keep_their_target() {
        let beq = 0x54FFFFE0u32.to_le_bytes(); // b.eq -4
        assert_eq!(force_branch(Arch::Arm64, &beq).unwrap(), 0x17FFFFFFu32.to_le_bytes());
        assert_eq!(invert_branch(Arch::Arm64, &beq).unwrap(), 0x54FFFFE1u32.to_le_bytes());
        assert!(dis(Arch::Arm64, &invert_branch(Arch::Arm64, &0x34000040u32.to_le_bytes()).unwrap())[0].0.starts_with("cbnz"));
    }

    #[test]
    fn nop_lengths() {
        assert_eq!(nops(Arch::X64, false, 3).unwrap(), [0x90; 3]);
        assert!(nops(Arch::Arm64, false, 6).is_none());
        assert_eq!(dis(Arch::Arm64, &nops(Arch::Arm64, false, 4).unwrap())[0].0, "nop");
    }
}
