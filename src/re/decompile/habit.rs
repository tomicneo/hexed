//! How a function of 32-bit x86 wants to be called, as its own code shows where nobody says it.
use super::Call;
use iced_x86::{Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Habit {
    pub call: Call,
    /// Bytes of arguments that it takes from the stack before it returns.
    pub pops: u16,
}

/// `None` if `code`, which begins at `va`, does not return. `other` is asked about a function that it
/// goes on in, which returns for it.
pub(super) fn of(code: &[u8], va: u64, other: impl FnOnce(u64) -> Option<Habit>) -> Option<Habit> {
    let mut info = InstructionInfoFactory::new();
    // Whether ecx and edx are used as they came, while they may still be as they came.
    let (mut used, mut free, mut last) = ([false; 2], [true; 2], None);
    let habit = |used: [bool; 2], pops: u16| {
        let call = match (used, pops) {
            ([true, true], _) => Call::Fastcall,
            ([true, false], _) => Call::Thiscall,
            ([false, _], 0) => Call::Cdecl,
            _ => Call::Stdcall,
        };
        Habit { call, pops }
    };
    for i in Decoder::with_ip(32, code, va, DecoderOptions::NONE).into_iter().take_while(|i| !i.is_invalid()) {
        // Only to make room.
        let room = i.mnemonic() == Mnemonic::Push && i.op0_register() == Register::ECX;
        for r in info.info(&i).used_registers().iter().filter(|_| !room) {
            let Some(n) = [Register::ECX, Register::EDX].iter().position(|x| *x == r.register().full_register32()) else { continue };
            used[n] |= free[n] && matches!(r.access(), OpAccess::Read | OpAccess::ReadWrite | OpAccess::CondRead | OpAccess::ReadCondWrite);
            free[n] &= matches!(r.access(), OpAccess::Read | OpAccess::CondRead);
        }
        match i.flow_control() {
            FlowControl::Return => {
                return Some(habit(used, if i.op0_kind() == OpKind::Immediate16 { i.immediate16() } else { 0 }));
            }
            // Nothing but a way to the other one.
            FlowControl::UnconditionalBranch if i.ip() == va => return other(i.near_branch_target()),
            FlowControl::Next | FlowControl::ConditionalBranch => {}
            // What comes behind a jump was reached from elsewhere, and a call leaves nothing in them.
            flow => {
                if flow == FlowControl::UnconditionalBranch && !(va..va + code.len() as u64).contains(&i.near_branch_target()) {
                    last = Some(i.near_branch_target());
                }
                free = [false; 2];
            }
        }
    }
    other(last?).map(|o| habit(used, o.pops))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_shows_it() {
        let says = |code: &[u8]| of(code, 0x1000, |to| (to == 0x1100).then_some(Habit { call: Call::Thiscall, pops: 12 })).map(|h| (h.call, h.pops));
        // mov eax, [esp+4]; ret
        assert_eq!(says(&[0x8B, 0x44, 0x24, 4, 0xC3]), Some((Call::Cdecl, 0)));
        // push ecx; mov eax, [esp+8]; pop ecx; ret 8
        assert_eq!(says(&[0x51, 0x8B, 0x44, 0x24, 8, 0x59, 0xC2, 8, 0]), Some((Call::Stdcall, 8)));
        // mov eax, [ecx]; ret 4
        assert_eq!(says(&[0x8B, 0x01, 0xC2, 4, 0]), Some((Call::Thiscall, 4)));
        // lea eax, [ecx+edx]; ret
        assert_eq!(says(&[0x8D, 0x04, 0x11, 0xC3]), Some((Call::Fastcall, 0)));
        // xor ecx, ecx; mov eax, ecx; ret
        assert_eq!(says(&[0x33, 0xC9, 0x8B, 0xC1, 0xC3]), Some((Call::Cdecl, 0)));
        // call +0; mov eax, ecx; ret
        assert_eq!(says(&[0xE8, 0, 0, 0, 0, 0x8B, 0xC1, 0xC3]), Some((Call::Cdecl, 0)));
        assert_eq!(says(&[0xEB, 0xFE]), None);
        // jmp 1100, and the same behind xor eax, eax
        assert_eq!(says(&[0xE9, 0xFB, 0, 0, 0]), Some((Call::Thiscall, 12)));
        assert_eq!(says(&[0x33, 0xC0, 0xE9, 0xF9, 0, 0, 0]), Some((Call::Stdcall, 12)));
    }
}
