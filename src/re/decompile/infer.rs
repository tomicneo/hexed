//! What pointers lead to where nobody says so: worked out from how the finished code uses them, with
//! the structures of Windows that hexed knows. A module begins with its DOS header, that leads to
//! the NT headers, those to the export directory, and so on to its names. All of it is a guess.
use super::{
    engine::Names,
    print::{self, Held},
    *,
};
use ghidra_decompiler::{
    architecture::Architecture,
    database::SymbolId,
    error::Result as Made,
    funcdata::Funcdata,
    op::{OpId, PcodeOp},
    opcodes::OpCode,
    oplist::LinkedNode,
    varnode::VarnodeId,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

/// How far a value is followed back to where it comes from.
const DEEP: u32 = 64;

/// What is known of a number.
#[derive(Clone, Default, PartialEq)]
struct Value {
    /// The start of a module is part of it.
    module: bool,
    /// So is an offset from there, which leads to this.
    rva: Option<Rc<Lead>>,
    /// Or it leads to this by itself.
    to: Option<Rc<Lead>>,
    by: i64,
    /// And something else was added, such as an index.
    far: bool,
    /// A number from a field that leads nowhere.
    number: Option<Rc<Lead>>,
}

impl Value {
    /// The type of what is there.
    fn of(&self) -> Option<String> {
        match self {
            Value { to: Some(to), .. } => Some(to.to.clone()),
            Value { module: true, rva: None, far: false, .. } => Some("IMAGE_DOS_HEADER".into()),
            _ => None,
        }
    }
}

struct Infer<'a> {
    f: &'a mut Funcdata,
    glb: &'a mut Architecture,
    names: &'a Names,
    modules: HashSet<VarnodeId>,
    told: HashMap<VarnodeId, Rc<Lead>>,
    /// `None` while it is being worked out.
    known: HashMap<VarnodeId, Option<Option<Value>>>,
    asked: HashMap<(String, i64, bool), Option<Rc<Lead>>>,
}

pub fn all(f: &Funcdata) -> Vec<OpId> {
    std::iter::successors(f.begin_op_alive(), |&op| f.op(op).links(PcodeOp::INSERT_LIST).next).collect()
}

/// A name for a variable that has none from elsewhere, and mostly a type.
pub struct Found {
    pub local: Local,
    /// Its place among the parameters, if it is one.
    pub param: Option<usize>,
}

#[derive(Default)]
pub struct Inferred {
    pub variables: Vec<Found>,
    /// Instructions that use a field of a struct, that, and where the field is.
    pub fields: Vec<(u64, String, u32)>,
}

/// `None` if there is nothing to go by.
pub fn infer(f: &mut Funcdata, glb: &mut Architecture, names: &Names, frame: &Frame) -> Made<Option<Inferred>> {
    let mut i = Infer { f, glb, names, modules: HashSet::new(), told: HashMap::new(), known: HashMap::new(), asked: HashMap::new() };
    let ops = all(i.f);
    i.find_modules(&ops);
    i.find_blocks(&ops);
    i.take(&ops, &frame.bases);
    let variables = i.variables(&ops)?;
    let fields = i.fields(&ops);
    Ok((!variables.is_empty() || !fields.is_empty()).then_some(Inferred { variables, fields }))
}

impl Infer<'_> {
    fn lead(&mut self, of: &str, at: i64, any: bool) -> Option<Rc<Lead>> {
        let key = (of.to_string(), at, any);
        if let Some(l) = self.asked.get(&key) {
            return l.clone();
        }
        let l = self.names.lead(of, at, any).map(Rc::new);
        self.asked.insert(key, l.clone());
        l
    }

    /// The value behind copies and wider forms of it.
    fn root(&self, mut v: VarnodeId) -> VarnodeId {
        for _ in 0..DEEP {
            let Some(op) = self.f.vn(v).get_def().map(|d| self.f.op(d)) else { break };
            if !matches!(op.code(), OpCode::Copy | OpCode::Cast | OpCode::Indirect | OpCode::IntZext | OpCode::IntSext) {
                break;
            }
            v = op.get_in(0);
        }
        v
    }

    /// What a sum is made of: numbers put together, and the roots of all else.
    fn terms(&self, v: VarnodeId, deep: u32, out: &mut Vec<VarnodeId>) -> i64 {
        let v = self.root(v);
        let n = self.f.vn(v);
        if n.is_constant() {
            return signed(n.get_offset(), n.get_size());
        }
        let Some(op) = n.get_def().map(|d| self.f.op(d)).filter(|_| deep < DEEP) else {
            out.push(v);
            return 0;
        };
        match op.code() {
            OpCode::IntAdd | OpCode::Ptrsub | OpCode::Ptradd if op.code() != OpCode::Ptradd || self.f.vn(op.get_in(2)).constant_match(1) => self.terms(op.get_in(0), deep + 1, out).wrapping_add(self.terms(op.get_in(1), deep + 1, out)),
            _ => {
                out.push(v);
                0
            }
        }
    }

    /// Whoever adds to an address what stands 3C behind it goes from the start of a module to its headers.
    fn find_modules(&mut self, ops: &[OpId]) {
        let mut loads: HashMap<VarnodeId, VarnodeId> = HashMap::new();
        for &op in ops {
            let o = self.f.op(op);
            if o.code() == OpCode::Load && o.get_out().is_some_and(|v| self.f.vn(v).get_size() == 4) {
                let mut from = vec![];
                if self.terms(o.get_in(1), 0, &mut from) == 0x3C && from.len() == 1 {
                    loads.insert(o.get_out().unwrap(), from[0]);
                }
            }
        }
        for &op in ops.iter().filter(|_| !loads.is_empty()) {
            if let (OpCode::IntAdd | OpCode::Ptradd, Some(out)) = (self.f.op(op).code(), self.f.op(op).get_out()) {
                let mut parts = vec![];
                self.terms(out, 0, &mut parts);
                self.modules.extend(parts.iter().filter_map(|p| loads.get(p)).filter(|from| parts.contains(from)));
            }
        }
    }

    /// The register that leads to what Windows keeps for each thread.
    fn find_blocks(&mut self, ops: &[OpId]) {
        let block = self.names.windows().then(|| self.lead("TEB*", 0, false)).flatten();
        let Some(block) = block else { return };
        for &op in ops {
            let o = self.f.op(op);
            for v in (0..o.num_input()).map(|i| o.get_in(i)) {
                if self.f.vn(v).is_input() && print::register(self.glb, self.f.vn(v).get_addr(), self.f.vn(v).get_size()).is_some_and(|n| n == "GS_OFFSET" || n == "FS_OFFSET") {
                    self.told.insert(v, block.clone());
                }
            }
        }
    }

    /// What is known of registers at instructions that go to memory.
    fn take(&mut self, ops: &[OpId], bases: &[(u64, i64, String)]) {
        for &op in ops.iter().filter(|_| !bases.is_empty()) {
            let o = self.f.op(op);
            let at = o.get_addr().get_offset();
            if !matches!(o.code(), OpCode::Load | OpCode::Store) {
                continue;
            }
            let mut from = vec![];
            let by = self.terms(o.get_in(1), 0, &mut from);
            for (_, _, ty) in bases.iter().filter(|b| b.0 == at && b.1 == by && from.len() == 1) {
                if let Some(l) = self.lead(&format!("{ty}*"), 0, false) {
                    self.told.entry(from[0]).or_insert(l);
                }
            }
        }
    }

    fn value(&mut self, v: VarnodeId, deep: u32) -> Option<Value> {
        let v = self.root(v);
        if let Some(k) = self.known.get(&v) {
            return k.clone().flatten();
        }
        if self.modules.contains(&v) {
            return Some(Value { module: true, ..Default::default() });
        }
        if let Some(to) = self.told.get(&v) {
            return Some(Value { to: Some(to.clone()), ..Default::default() });
        }
        let op = self.f.vn(v).get_def().filter(|_| deep < DEEP)?;
        self.known.insert(v, None);
        let made = self.made(op, deep + 1);
        self.known.insert(v, Some(made.clone()));
        made
    }

    /// The same, if it leads somewhere.
    fn place(&mut self, v: VarnodeId, deep: u32) -> Option<Value> {
        self.value(v, deep).filter(|v| v.number.is_none())
    }

    fn made(&mut self, op: OpId, deep: u32) -> Option<Value> {
        let o = self.f.op(op);
        let size = self.f.vn(o.get_out()?).get_size() as u32;
        let ins: Vec<VarnodeId> = (0..o.num_input()).map(|i| o.get_in(i)).collect();
        match o.code() {
            OpCode::Load => {
                let at = self.place(ins[1], deep)?;
                let of = at.of()?;
                let l = self.lead(&of, at.by, at.far).filter(|l| l.size == size)?;
                Some(if l.to.is_empty() { Value { number: Some(l), ..Default::default() } } else if l.module { Value { rva: Some(l), ..Default::default() } } else { Value { to: Some(l), ..Default::default() } })
            }
            OpCode::IntAdd | OpCode::Ptrsub | OpCode::Ptradd => {
                let scale = if o.code() == OpCode::Ptradd { signed(self.f.vn(ins[2]).get_offset(), self.f.vn(ins[2]).get_size()) } else { 1 };
                let number = self.f.vn(self.root(ins[1]));
                if number.is_constant() {
                    let by = signed(number.get_offset(), number.get_size()).wrapping_mul(scale);
                    let v = self.place(ins[0], deep)?;
                    return Some(Value { by: v.by.wrapping_add(by), ..v });
                }
                let (a, b) = (self.place(ins[0], deep), self.place(ins[1], deep));
                let (a, b) = match (a, b) {
                    (Some(a), Some(b)) => (a, b),
                    (Some(one), None) | (None, Some(one)) => return Some(Value { far: true, ..one }),
                    (None, None) => return None,
                };
                let (by, far) = (a.by.wrapping_add(b.by), a.far || b.far);
                match (a.module || b.module, a.rva.or(b.rva), a.to.is_some() || b.to.is_some()) {
                    (true, rva @ Some(_), false) => Some(Value { to: rva, by, far, ..Default::default() }),
                    _ => None,
                }
            }
            OpCode::Multiequal => {
                let mut all: Option<Value> = None;
                for v in ins {
                    let v = self.root(v);
                    // A loop leads back here, and nothing at all is no other value.
                    if self.f.vn(v).is_constant() || matches!(self.known.get(&v), Some(None)) {
                        continue;
                    }
                    let one = self.value(v, deep)?;
                    match &mut all {
                        None => all = Some(one),
                        Some(all) if (all.module, &all.rva, &all.to, &all.number) == (one.module, &one.rva, &one.to, &one.number) => all.far |= one.far || all.by != one.by,
                        _ => return None,
                    }
                }
                all
            }
            _ => None,
        }
    }

    /// Those variables that never hold anything else.
    fn variables(&mut self, ops: &[OpId]) -> Made<Vec<Found>> {
        let mut values: Vec<VarnodeId> = ops.iter().flat_map(|&op| {
            let o = self.f.op(op);
            (0..o.num_input()).map(|i| o.get_in(i)).chain(o.get_out()).collect::<Vec<_>>()
        }).collect();
        let mut seen = HashSet::new();
        values.retain(|v| seen.insert(*v) && !self.f.vn(*v).is_constant());
        let pointer = self.glb.manager.get_default_data_space().map_or(8, |s| s.get_addr_size()) as i32;
        let mut out: Vec<(Held, Option<Rc<Lead>>)> = vec![];
        // Variables for the start of a module, and whether its header is read through them.
        let mut starts: Vec<(SymbolId, bool)> = vec![];
        for v in values {
            let Some(symbol) = self.f.vn(v).get_high_option().and_then(|h| self.f.high_get_symbol(h, self.glb)) else { continue };
            let Some(held) = print::held(self.glb, symbol)? else { continue };
            let lead = match self.value(v, 0) {
                Some(Value { module: true, rva: None, by: 0, far: false, .. }) => {
                    let header = self.f.vn(v).descend().iter().map(|&op| self.f.op(op)).any(|o| matches!(o.code(), OpCode::IntAdd | OpCode::Ptrsub) && self.f.vn(o.get_in(1)).constant_match(0x3C));
                    match starts.iter_mut().find(|s| s.0 == symbol) {
                        Some(s) => s.1 |= header,
                        None => starts.push((symbol, header)),
                    }
                    // Sums with it read best where it is a number, and without a sign they need no casts.
                    Some(Rc::new(Lead { to: String::new(), ty: Ty::Uint(pointer as u8), plain: true, name: "module".into(), module: false, size: pointer as u32 }))
                }
                Some(Value { module: false, rva: Some(l), by: 0, far: false, .. }) => Some(Rc::new(Lead { to: String::new(), name: format!("{}Rva", l.name), ..Lead::clone(&l) })),
                Some(Value { number: Some(l), .. }) => Some(l),
                Some(Value { to: Some(l), by, far, .. }) if self.f.vn(v).get_size() == pointer && (far && l.plain || by == 0 && !far) => Some(l),
                _ => None,
            };
            match out.iter_mut().find(|o| o.0 == held) {
                None => out.push((held, lead)),
                Some(o) if o.1.as_ref().map(|l| (&l.to, &l.name)) != lead.as_ref().map(|l| (&l.to, &l.name)) => o.1 = None,
                Some(_) => {}
            }
        }
        // Unless the header has a variable of its own.
        let own = starts.iter().any(|s| !s.1);
        for (held, lead) in out.iter_mut().filter(|o| own && o.1.is_some()) {
            if starts.contains(&(held.symbol, true)) {
                *lead = self.lead("IMAGE_DOS_HEADER*", 0, false).map(|l| Rc::new(Lead { name: "dosHeader".into(), ..Lead::clone(&l) }));
            }
        }
        for (held, lead) in out.iter_mut().filter(|o| o.1.is_none() && o.0.param.is_some()) {
            if self.is_text(held, ops) {
                *lead = self.lead("char*", 0, false);
            }
        }
        // The room that x64 has for arguments only holds them once more.
        let own = |h: &Held| !h.locked && (h.param.is_some() || !matches!(h.storage, Some(Storage::Stack(1..))));
        Ok(out.into_iter().filter(|o| own(&o.0)).filter_map(|(held, lead)| {
            let lead = lead?;
            Some(Found { local: Local { storage: held.storage?, name: lead.name.clone(), ty: if lead.to.is_empty() { Some(lead.ty.clone()).filter(|t| *t != Ty::Void) } else { Some(lead.ty.clone().to()) } }, param: held.param })
        }).collect())
    }

    fn fields(&mut self, ops: &[OpId]) -> Vec<(u64, String, u32)> {
        let mut out = vec![];
        for &op in ops {
            let o = self.f.op(op);
            let (code, at) = (o.code(), o.get_addr().get_offset());
            if !matches!(code, OpCode::Load | OpCode::Store) {
                continue;
            }
            let place = o.get_in(1);
            if let Some(v) = self.place(place, 0).filter(|v| !v.far && v.to.as_ref().is_none_or(|t| !t.plain))
                && let (Some(of), Ok(by)) = (v.of(), u32::try_from(v.by))
            {
                out.push((at, of, by));
            }
        }
        out
    }

    /// Whether only single characters are ever read by a parameter. That alone says little of numbers.
    fn is_text(&mut self, held: &Held, ops: &[OpId]) -> bool {
        let pointer = self.glb.manager.get_default_data_space().map_or(8, |s| s.get_addr_size()) as i32;
        let mut found = false;
        for &op in ops {
            let o = self.f.op(op);
            let what = match o.code() {
                OpCode::Load => o.get_out(),
                OpCode::Store => Some(o.get_in(2)),
                _ => None,
            };
            let Some(what) = what else { continue };
            let mut from = vec![];
            self.terms(o.get_in(1), 0, &mut from);
            // What counts up from a number is an index.
            let counts = |v: &VarnodeId| self.f.vn(*v).get_def().map(|d| self.f.op(d)).is_some_and(|o| o.code() == OpCode::Multiequal && (0..o.num_input()).any(|i| self.f.vn(self.root(o.get_in(i))).is_constant()));
            from.retain(|v| self.f.vn(*v).get_size() == pointer && !counts(v));
            let size = self.f.vn(what).get_size();
            let ours: Vec<bool> = from.iter().map(|v| self.f.vn(*v).get_high_option()).collect::<Vec<_>>().into_iter().map(|h| h.and_then(|h| self.f.high_get_symbol(h, self.glb)) == Some(held.symbol)).collect();
            if ours.contains(&true) {
                if size != 1 || ours.len() != 1 {
                    return false;
                }
                found = true;
            }
        }
        found
    }
}

fn signed(n: u64, size: i32) -> i64 {
    let unused = 64 - 8 * size.clamp(1, 8);
    (n << unused) as i64 >> unused
}
