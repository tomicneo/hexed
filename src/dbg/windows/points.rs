//! Breakpoints: where they are, whether they apply, and the four debug registers.
use crate::{
    core::ask::{Ask, Template},
    dbg::{Access, Armed, Breakpoint, Place, Then, Trigger},
    re::image::Arch,
};

pub struct Point {
    pub id: u32,
    pub spec: Breakpoint,
    pub address: Option<u64>,
    pub hits: u64,
    condition: Option<Ask>,
    /// Of a `Place::Path`.
    path: Option<Ask>,
    /// What it writes.
    log: Option<Template>,
    /// What was in the memory that it watches the last time anybody looked.
    pub seen: Option<u64>,
    /// It has been said that some of its hits go by unseen.
    pub spared: bool,
    /// Why the condition cannot be used.
    pub misread: String,
    /// Why it is not in place.
    pub trouble: String,
}

impl Point {
    pub fn new(id: u32, spec: Breakpoint) -> Self {
        Self { id, spec, address: None, hits: 0, condition: None, path: None, log: None, seen: None, spared: false, misread: String::new(), trouble: String::new() }
    }

    pub fn condition(&self) -> Option<&Ask> {
        self.condition.as_ref()
    }
    pub fn path(&self) -> Option<&Ask> {
        self.path.as_ref()
    }
    pub fn template(&self) -> Option<&Template> {
        self.log.as_ref()
    }

    pub fn compile(&mut self, arch: Arch) {
        self.misread.clear();
        let lowered = &self.spec.lowered;
        // The text is read only if nobody has looked up its names. One that is left in it is a mistake.
        let read = |text: &str| Ask::parse(text, arch.ptr_size() as u32 * 8).and_then(|a| a.lower(&|_| None));
        self.condition = match (&lowered.condition, self.spec.condition.trim()) {
            (Some(a), _) => Some(a.clone()),
            (None, "") => None,
            (None, text) => read(text).map_err(|e| self.misread = e.text).ok(),
        };
        self.path = match (&self.spec.place, &lowered.place) {
            (Place::Path(_), Some(a)) => Some(a.clone()),
            (Place::Path(text), None) => Ask::parse(text, arch.ptr_size() as u32 * 8).map_err(|e| self.misread = e.text).ok(),
            _ => None,
        };
        let bits = arch.ptr_size() as u32 * 8;
        self.log = match (&lowered.log, self.spec.log.trim()) {
            // Nothing is asked for in particular, and there is more to say than a line of text.
            (_, "") => None,
            (Some(t), _) => Some(t.clone()),
            (None, text) => Template::parse(text, bits).and_then(|t| t.lower(&|_| None)).map_err(|e| self.misread = e.text).ok(),
        };
    }

    pub fn armed(&self) -> Armed {
        let error = if self.misread.is_empty() { self.trouble.clone() } else { self.misread.clone() };
        Armed { id: self.id, spec: self.spec.clone(), address: self.address, hits: self.hits, error }
    }

    pub fn software(&self) -> bool {
        self.spec.enabled && self.spec.trigger == Trigger::Execute
    }

    /// A thread that gets to its address or touches it is noticed.
    pub fn waits(&self) -> bool {
        self.executes() || self.spec.enabled && self.spec.trigger.slot().is_some()
    }

    /// It only writes something down each time, so a few can be left out where there are too many.
    pub fn quiet(&self) -> bool {
        self.waits() && self.spec.then != Then::Stop && !self.spec.once && self.condition.is_none() && self.misread.is_empty()
    }

    /// Stops when code at its address is about to run.
    pub fn executes(&self) -> bool {
        self.spec.enabled && self.spec.trigger.runs()
    }
}

/// One debug register in use.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Slot {
    pub id: u32,
    pub address: u64,
    /// The four bits for this register in dr7.
    control: u64,
}

impl Slot {
    pub fn executes(&self) -> bool {
        self.control == 0
    }
}

/// Hand out the debug registers in the order the breakpoints were made.
pub fn assign(points: &mut [Point]) -> [Option<Slot>; 4] {
    let mut slots = [None; 4];
    for p in points.iter_mut() {
        let Some((access, size)) = p.spec.trigger.slot() else { continue };
        let (Some(address), true) = (p.address, p.spec.enabled) else { continue };
        let access = match access {
            Access::Execute => 0,
            Access::Write => 1,
            Access::ReadWrite => 3,
        };
        let length = match size {
            1 => 0,
            2 => 1,
            4 => 3,
            8 => 2,
            _ => {
                p.trouble = "A watched value is 1, 2, 4 or 8 bytes long".into();
                continue;
            }
        };
        if address % size as u64 != 0 {
            p.trouble = format!("The address of {size} watched bytes must be a multiple of {size}");
            continue;
        }
        match slots.iter_mut().find(|s| s.is_none()) {
            Some(s) => *s = Some(Slot { id: p.id, address, control: access | length << 2 }),
            None => p.trouble = "All four debug registers are in use".into(),
        }
    }
    slots
}

/// dr0 to dr3, dr6 and dr7.
pub fn registers(slots: &[Option<Slot>; 4]) -> [u64; 6] {
    let mut r = [0; 6];
    for (i, s) in slots.iter().enumerate() {
        if let Some(s) = s {
            r[i] = s.address;
            r[5] |= 1 << (i * 2) | s.control << (16 + i * 4);
        }
    }
    r
}

/// Whether a thread has the debug registers it should have, apart from what dr6 reports.
pub fn same(have: &[u64; 6], want: &[u64; 6]) -> bool {
    // Bits 8 to 15 of dr7 are not ours.
    have[..4] == want[..4] && have[5] & 0xFFFF_00FF == want[5]
}

/// What dr6 says about a trap that is on its way, for the debug registers that are to come: a breakpoint
/// may be in another one then, or gone.
pub fn told(have: &[u64; 6], want: &[u64; 6]) -> u64 {
    let watches = |r: &[u64; 6], i: usize| (r[5] >> (i * 2) & 3 != 0).then_some((r[i], r[5] >> (16 + i * 4) & 0xF));
    let stays = |new: &usize| (0..4).any(|old| have[4] >> old & 1 != 0 && watches(have, old).is_some_and(|w| watches(want, *new) == Some(w)));
    have[4] & !0xF | (0..4).filter(stays).map(|i| 1 << i).sum::<u64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trap_follows_its_breakpoint() {
        let slot = |address, control| Some(Slot { id: 0, address, control });
        let mut have = registers(&[slot(1, 0), slot(8, 0xD), slot(3, 0), slot(8, 0xD)]);
        have[4] = 0xFFFF_0FFA;
        for (slots, bits) in [([slot(8, 0xD), slot(3, 0), slot(8, 0xD), None], 5), ([slot(1, 0), slot(8, 0xF), None, None], 0), ([None; 4], 0)] {
            assert_eq!(told(&have, &registers(&slots)), 0xFFFF_0FF0 | bits);
        }
    }

    #[test]
    fn debug_registers() {
        let at = |a, trigger| Point { address: Some(a), ..Point::new(1, Breakpoint { trigger, ..Breakpoint::at(Place::Address(a)) }) };
        let mut v = [at(0x1001, Trigger::Write(4)), at(0x1000, Trigger::Write(4)), at(0x5, Trigger::ExecuteHardware), at(0x2000, Trigger::ReadWrite(8))];
        let slots = assign(&mut v);
        assert!(v[0].trouble.contains("multiple of 4"));
        assert_eq!(registers(&slots), [0x1000, 5, 0x2000, 0, 0, 0b010101 | 0b1101 << 16 | 0b1011 << 24]);
        let mut many: Vec<_> = (0..5).map(|_| at(8, Trigger::Write(1))).collect();
        assign(&mut many);
        assert_eq!(many.iter().filter(|p| !p.trouble.is_empty()).count(), 1);
    }
}
