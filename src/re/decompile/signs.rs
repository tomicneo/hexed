//! C takes numbers smaller than an `int` for one, so `1 - b` with a byte can be below 0 there, where the
//! code compares, divides or shifts it as a number without a sign. A `U` behind one of the constants makes
//! the whole of it one without a sign in C too.
use super::infer::all;
use ghidra_decompiler::{
    funcdata::Funcdata,
    opcodes::OpCode,
    varnode::VarnodeId,
};

/// What C would make of a value, if it takes it for an `int`.
#[derive(Default)]
struct Int {
    /// It can be below 0.
    negative: bool,
    /// A constant in it that can say otherwise.
    constant: Option<VarnodeId>,
}

pub fn keep(f: &mut Funcdata) {
    for op in all(f) {
        let o = f.op(op);
        let both = match o.code() {
            OpCode::IntLess | OpCode::IntLessequal | OpCode::IntDiv | OpCode::IntRem => true,
            OpCode::IntRight => false,
            _ => continue,
        };
        // One without a sign makes the other one so too.
        let Some(left) = int(f, o.get_in(0), 0) else { continue };
        let Some(right) = int(f, o.get_in(1), 0).or((!both).then(Int::default)) else { continue };
        if (left.negative || both && right.negative)
            && let Some(v) = left.constant.or(right.constant.filter(|_| both))
        {
            f.vn_mut(v).set_unsigned_print();
        }
    }
}

/// `None` for one that is no `int` in C, or too much to look at.
fn int(f: &Funcdata, v: VarnodeId, depth: u32) -> Option<Int> {
    let value = f.vn(v);
    if value.is_constant() {
        return (!value.is_unsigned_print() && value.get_size() <= 4).then_some(Int { negative: false, constant: Some(v) });
    }
    if !value.is_implied() || depth > 8 {
        return (value.get_size() < 4).then(Int::default);
    }
    let o = f.op(value.get_def()?);
    let of = |i| int(f, o.get_in(i), depth + 1);
    match o.code() {
        OpCode::IntZext | OpCode::IntSext if f.vn(o.get_in(0)).get_size() < 4 && value.get_size() == 4 => Some(Int::default()),
        OpCode::IntSub | OpCode::IntMult | OpCode::IntAdd => {
            let (a, b) = (of(0)?, of(1)?);
            let below = f.vn(o.get_in(1)).is_constant() && f.vn(o.get_in(1)).get_offset() >> 31 & 1 != 0;
            Some(Int { negative: a.negative || b.negative || o.code() != OpCode::IntAdd || below, constant: a.constant.or(b.constant) })
        }
        OpCode::Int2comp | OpCode::IntNegate => Some(Int { negative: true, ..of(0)? }),
        _ => None,
    }
}
