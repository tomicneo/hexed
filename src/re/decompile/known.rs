//! What hexed knows of a file, put so that the decompiler can use it.
use super::{catches::Catch, *};
use crate::{
    core::buffer::Snapshot,
    re::{
        call::{self, Conv, Form, Sig},
        evidence,
        image::{Arch, Image, Symbol, SymbolKind},
        know::{self, Knowledge},
        sym::{Source, derive::api},
        types::{Anchor, Field, Kind as Def, Origin, Prim, Type, parse, read},
    },
};
use iced_x86::{Decoder, DecoderOptions, OpKind, Register};
use std::collections::BTreeSet;

/// Text in constant memory gets this long at most.
const TEXT: usize = 4096;

/// A document, or a running program as one.
pub struct Known<'a> {
    pub image: &'a Image,
    pub snap: &'a Snapshot,
    pub know: &'a Knowledge,
    /// Remarks on file offsets. Those that hexed makes itself mostly say again what stands there.
    pub notes: &'a BTreeMap<u64, String>,
    /// 32-bit ARM code is in the short form, as all of Windows is.
    pub thumb: bool,
    /// Where indirect calls went whenever the program ran.
    pub went: &'a BTreeMap<u64, u64>,
}

impl Known<'_> {
    fn bits(&self) -> u32 {
        self.image.arch.ptr_size() as u32 * 8
    }

    fn sig(&self, va: u64, symbol: Option<&Symbol>) -> Option<Sig> {
        // What was seen in calls says nothing of further arguments.
        let known = self.know.sigs.get(&va).filter(|s| s.origin >= Origin::Known).map(|s| Sig::clone(s));
        known.or_else(|| know::described(symbol?, &self.know.types, self.bits())).or_else(|| call::windows(&symbol?.name, self.bits()))
    }

    fn function(&self, va: u64, symbol: Option<&Symbol>) -> Function {
        let name = symbol.map_or("", |s| s.name.rsplit_once('!').map_or(&*s.name, |n| n.1));
        let name = name.strip_prefix("__imp_").unwrap_or(name);
        let proto = self.told(va, symbol);
        Function { habit: if proto.is_none() { self.shown(va, 0) } else { None }, proto, ends: ends(name) }
    }

    /// What a function takes, with the names that its author gave.
    fn told(&self, va: u64, symbol: Option<&Symbol>) -> Option<Proto> {
        let sig = self.sig(va, symbol)?;
        let mut proto = self.proto(&sig);
        if sig.origin < Origin::User {
            // Only the place among the others, which would become the name of what a caller gives.
            for (name, _) in proto.params.iter_mut().filter(|p| p.0.strip_prefix("arg").is_some_and(|n| n.parse::<u8>().is_ok())) {
                name.clear();
            }
            // Those that came in registers of x86 may be missing there.
            let source = self.know.locals.as_ref().map(|l| l.arguments(va)).filter(|s| s.len() == proto.params.len()).unwrap_or_default();
            for (p, (name, ty)) in proto.params.iter_mut().zip(source) {
                *p = (name, self.ty(&ty).unwrap_or(p.1.clone()));
            }
        }
        Some(proto)
    }

    fn proto(&self, sig: &Sig) -> Proto {
        let written = |t: &Option<Type>, form| t.as_ref().map_or_else(|| self.form(form), ty);
        let mut proto = Proto { ret: written(&sig.returns, &sig.ret), ..Default::default() };
        // Where to write what is returned: the decompiler adds it by itself.
        let hidden = sig.params.iter().take(2).position(|p| sig.returns.is_some() && p.name == "result" && p.out);
        for (_, p) in sig.params.iter().enumerate().filter(|p| Some(p.0) != hidden) {
            if p.more() {
                proto.more = true;
            } else if p.goes_on() {
                if let Some(last) = proto.params.last_mut().filter(|p| p.1 == Ty::Bytes(4)) {
                    last.1 = Ty::Bytes(8);
                }
            } else {
                proto.params.push((p.name.replace(|c: char| !c.is_alphanumeric() && c != '_', "_"), written(&p.ty, &p.form)));
            }
        }
        proto.call = match sig.bits32 {
            // The place for the result comes behind an object, and before all else.
            _ if self.bits() == 64 => (hidden == Some(1)).then_some(Call::Thiscall),
            _ if call::member(sig) => Some(Call::Thiscall),
            Conv::Fast(..) => Some(Call::Fastcall),
            Conv::Caller => Some(Call::Cdecl),
            Conv::Callee(_) => Some(Call::Stdcall),
            Conv::Unknown => None,
        };
        proto
    }

    /// How a function that nobody describes wants to be called.
    fn shown(&self, va: u64, far: u32) -> Option<Habit> {
        if far > 3 || self.image.arch != Arch::X86 || !self.image.section_of(va)?.exec {
            return None;
        }
        let mut code = vec![0; self.end(va).saturating_sub(va).min(1 << 14) as usize];
        let n = self.bytes(va, &mut code);
        habit::of(&code[..n], va, |to| self.shown(to, far + 1))
    }

    /// Where a function ends at the latest.
    pub fn end(&self, function: u64) -> u64 {
        let next = self.know.starts.get(self.know.starts.partition_point(|&s| s <= function)).copied();
        self.image.section_of(function).map_or(function, |s| s.va.saturating_add(s.size)).min(next.unwrap_or(u64::MAX))
    }

    /// Instructions that go to memory by a register of which it is known where it leads.
    fn bases(&self, function: u64) -> Vec<(u64, i64, String)> {
        let end = self.end(function);
        let any = self.know.holds.range((function, 0)..(end, 0)).next().is_some();
        if !any || !matches!(self.image.arch, Arch::X64 | Arch::X86) {
            return vec![];
        }
        let mut code = vec![0; (end - function).min(1 << 18) as usize];
        let n = self.bytes(function, &mut code);
        Decoder::with_ip(self.bits(), &code[..n], function, DecoderOptions::NONE).into_iter().filter_map(|i| {
            let base = i.memory_base();
            if !i.op_kinds().any(|k| k == OpKind::Memory) || !base.is_gpr() || i.memory_index() != Register::None {
                return None;
            }
            let by = i.memory_displacement64();
            let by = if base.size() == 8 { by as i64 } else { by as i32 as i64 };
            Some((i.ip(), by, self.know.held(i.ip(), base.number() as u8)?.to_string()))
        }).collect()
    }

    /// The comments in a function, and what the text of the decompiler leaves out: where an
    /// exception goes.
    fn notes(&self, function: u64) -> Vec<(u64, String)> {
        let end = self.end(function);
        let mut out: Vec<(u64, String)> = vec![];
        if let (Some(a), Some(b)) = (self.image.va_to_offset(function), self.image.va_to_offset(end.saturating_sub(1))) {
            out.extend(self.notes.range(a..=b.max(a)).map(|(o, note)| (function + (o - a), note.clone())));
        }
        for [from, to, filter, handler] in self.guards(function).unwrap_or_default().into_iter().filter(|g| (function..end).contains(&g[0])) {
            out.push((from, match handler {
                0 => format!("After this, up to {to:X}, {filter:X} runs in any case."),
                _ => format!("An exception from here up to {to:X} can go on at {handler:X}."),
            }));
        }
        for (part, at) in self.catches(function, end).unwrap_or_default().into_iter().filter(|c| (function..end).contains(&c.0.start)) {
            let at: Vec<_> = at.iter().map(|at| format!("{at:X}")).collect();
            out.push((part.start, format!("An exception from here up to {:X} can be caught at {}.", part.end.min(end), at.join(" or "))));
        }
        out
    }

    /// Where exceptions of C++ are caught.
    fn catches(&self, function: u64, end: u64) -> Option<Vec<Catch>> {
        let bytes = |va, out: &mut [u8]| self.bytes(va, out);
        if self.image.arch == Arch::X86 {
            let mut code = vec![0; end.saturating_sub(function).min(1 << 18) as usize];
            let n = self.bytes(function, &mut code);
            return catches::narrow(&bytes, function, &code[..n]);
        }
        let (_, handler, data) = self.handled(function)?;
        // Its own name, or that of the import it jumps to.
        let mut jump = [0; 6];
        let to = (self.bytes(handler, &mut jump) == 6 && jump[..2] == [0xFF, 0x25]).then(|| handler.wrapping_add(6).wrapping_add_signed(i32::from_le_bytes(jump[2..].try_into().unwrap()) as i64));
        let new = [Some(handler), to].into_iter().flatten().filter_map(|va| know::symbol_at(self.image, va)).any(|s| ["__CxxFrameHandler4", "__GSHandlerCheck_EH4"].iter().any(|n| s.name.ends_with(n)));
        catches::wide(&bytes, self.image.base, function, data, new)
    }

    fn words(&self, va: u64) -> Option<[u64; 4]> {
        let mut b = [0; 16];
        (self.bytes(va, &mut b) == 16).then(|| [0, 4, 8, 12].map(|i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64))
    }

    /// Where an x64 function begins from the base of the image, what handles its exceptions, and the
    /// address of the data for that.
    fn handled(&self, function: u64) -> Option<(u64, u64, u64)> {
        let base = self.image.base;
        let table = self.image.sections.iter().find(|s| s.name == ".pdata" && self.image.arch == Arch::X64)?;
        let (mut low, mut high) = (0, table.size / 12);
        while low < high {
            let middle = (low + high) / 2;
            if self.words(table.va + middle * 12).is_some_and(|w| w[0] != 0 && base + w[0] < function) { low = middle + 1 } else { high = middle }
        }
        let [begin, _, info, _] = self.words(table.va + low * 12).filter(|w| base + w[0] == function)?;
        let head = self.words(base + info)?[0];
        // A handler is named behind the codes, of which there is an even number.
        if head >> 3 & 3 == 0 {
            return None;
        }
        let named = base + info + 4 + (head >> 16 & 0xFF).next_multiple_of(2) * 2;
        Some((begin, base + self.words(named)?[0], named + 4))
    }

    /// The parts of an x64 function under `__try`: their begin, their end, and the addresses of what
    /// decides, or of `__finally`, and of what comes then, or 0.
    fn guards(&self, function: u64) -> Option<Vec<[u64; 4]>> {
        let base = self.image.base;
        let (begin, _, list) = self.handled(function)?;
        let count = self.words(list)?[0];
        // The tables of other languages stand in the same place and look different.
        let parts: Vec<_> = (0..count.min(100)).map_while(|i| self.words(list + 4 + i * 16)).filter(|w| begin <= w[0] && w[0] < w[1] && w[1] < w[0] + 0x10_0000 && w[2] != 0).collect();
        (parts.len() as u64 == count).then(|| parts.into_iter().map(|w| [base + w[0], base + w[1], if w[2] == 1 { 1 } else { base + w[2] }, if w[3] == 0 { 0 } else { base + w[3] }]).collect())
    }

    /// The number of the argument that has its place in this word above the return address.
    fn argument(&self, proto: &Proto, word: usize) -> Option<usize> {
        let mut free = match proto.call {
            _ if self.bits() == 64 => 0,
            Some(Call::Thiscall) => 1,
            Some(Call::Fastcall) => 2,
            _ => 0,
        };
        let words = |t: &Ty| match t {
            _ if self.bits() == 64 => 1,
            Ty::Int(8) | Ty::Uint(8) | Ty::Bytes(8) | Ty::Float(8) => 2,
            Ty::Named(name) => self.know.types.size_of(&Type::Named(name.as_str().into())).div_ceil(4).max(1) as usize,
            _ => 1,
        };
        let mut at = 0;
        proto.params.iter().position(|(_, ty)| {
            if free > 0 && words(ty) == 1 && !matches!(ty, Ty::Float(_)) {
                free -= 1;
                return false;
            }
            at += words(ty);
            at > word
        })
    }

    fn form(&self, form: &Form) -> Ty {
        match form {
            Form::Any => Ty::Bytes(self.bits() as u8 / 8),
            Form::Number | Form::Flags("ERROR") => Ty::Uint(4),
            Form::Float(n) => Ty::Float(*n),
            Form::Text => Ty::Char(1).to(),
            Form::Wide => Ty::Char(2).to(),
            Form::Handle => Ty::Void.to(),
            Form::Status | Form::Bool => Ty::Int(4),
            Form::Flags(set) => Ty::Named((*set).into()),
            Form::To(name) => self.ty(name).unwrap_or(Ty::Void).to(),
            Form::Nothing => Ty::Void,
        }
    }

    fn ty(&self, text: &str) -> Option<Ty> {
        parse::expr(text, &self.know.types).ok().map(|t| ty(&t))
    }

    /// Type of the text that begins there, if it does.
    fn text(&self, va: u64) -> Option<Ty> {
        let mut bytes = vec![0; TEXT];
        let n = self.bytes(va, &mut bytes);
        let bytes = &bytes[..n];
        let end = bytes.iter().position(|&b| b == 0)?;
        let printable = |c: char| !c.is_control() || matches!(c, '\t' | '\n' | '\r');
        if str::from_utf8(&bytes[..end]).is_ok_and(|s| s.chars().count() >= 4 && s.chars().all(printable)) {
            return Some(Ty::Array(Box::new(Ty::Char(1)), end as u32 + 1));
        }
        let wide: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        let end = wide.len();
        let is_text = end >= 4 && end < bytes.len() / 2 && wide.iter().all(|&c| c < 0x250 && printable(c as u8 as char));
        is_text.then(|| Ty::Array(Box::new(Ty::Char(2)), end as u32 + 1))
    }
}

impl Context for Known<'_> {
    fn layout(&self) -> Layout {
        let sections = self.image.sections.iter().filter(|s| s.size > 0);
        Layout {
            cpu: Cpu::of(self.image.arch, self.thumb),
            windows: self.image.format.starts_with("PE") || self.image.is_memory(),
            sections: sections.map(|s| (s.va..s.va.saturating_add(s.vsize.max(s.size)), s.write)).collect(),
        }
    }

    fn bytes(&self, va: u64, out: &mut [u8]) -> usize {
        evidence::bytes(self.image, self.snap, va, out)
    }

    fn thing(&self, va: u64) -> Option<Thing> {
        let section = self.image.section_of(va)?;
        let symbol = know::symbol_at(self.image, va);
        let name = symbol.map(|s| s.name.clone());
        if symbol.is_some_and(|s| s.kind == SymbolKind::Import) {
            return Some(Thing { va, name: name?, is: Is::Import(self.function(va, symbol)), volatile: false });
        }
        if section.exec {
            // A name inside of a function is that of a place to jump to.
            let starts = &self.know.starts;
            let begins = starts.binary_search(&va).is_ok() || symbol.is_some_and(|s| starts.is_empty() || s.kind == SymbolKind::Export || s.detail.ends_with(')'));
            let (name, what) = begins.then(|| self.called(va))?;
            return Some(Thing { va, name, is: Is::Function(what), volatile: false });
        }
        // As a type of its own, and not of what it points to.
        let changes = |s: &Symbol| s.source == Source::Debug && (s.detail.starts_with("volatile ") && !s.detail.contains('*') || s.detail.split('[').next().is_some_and(|t| t.ends_with(" volatile")));
        let volatile = symbol.is_some_and(changes);
        let offset = self.image.va_to_offset(va);
        let text = if section.write { None } else { self.text(va) };
        // What is guessed to end somewhere, as a table of virtual functions is, may end before a text.
        let mark = offset.and_then(|o| self.know.marks.at(o).first().copied()).filter(|m| text.is_none() || Some(m.range.start) == offset);
        if let Some(mark) = mark {
            let start = va - (offset? - mark.range.start);
            let symbol = know::symbol_at(self.image, start);
            let (volatile, known) = (symbol.is_some_and(changes), symbol.map(|s| s.name.clone()));
            let name = Some(mark.name.clone()).filter(|n| !n.is_empty()).or(known);
            return Some(Thing { va: start, name: name.unwrap_or_else(|| format!("data_{start:X}")), is: Is::Data(Some(ty(&mark.ty))), volatile });
        }
        Some(Thing { va, name: name.unwrap_or_else(|| format!("data_{va:X}")), is: Is::Data(text), volatile })
    }

    fn called(&self, va: u64) -> (String, Function) {
        let symbol = know::symbol_at(self.image, va);
        (symbol.map_or_else(|| format!("sub_{va:X}"), |s| s.name.clone()), self.function(va, symbol))
    }

    fn shape(&self, name: &str) -> Option<Shape> {
        if let Some(set) = api::set(name) {
            return Some(Shape::Enum { size: 4, values: set.values.iter().map(|v| (v.0.into(), v.1 as u64)).collect() });
        }
        let def = self.know.types.get(name)?;
        // `struct HWND__ { int unused; }` only makes handles differ from each other.
        if name.ends_with("__") && matches!(&def.kind, Def::Struct(f) if f.len() == 1 && &*f[0].name == "unused") {
            return None;
        }
        // Code takes the first two letters of a program for a number, and never for a text.
        let field = |f: &Field| if &*f.name == "e_magic" { Ty::Named("WORD".into()) } else { ty(&f.ty) };
        let members = |fields: &[Field]| fields.iter().map(|f| Member { name: f.name.to_string(), ty: field(f), offset: f.offset, bits: f.bits }).collect();
        Some(match &def.kind {
            Def::Struct(fields) => Shape::Struct { size: def.size, fields: members(fields) },
            Def::Union(fields) => Shape::Union { size: def.size, fields: members(fields) },
            Def::Enum { values, .. } => Shape::Enum { size: def.size, values: values.iter().map(|v| (v.0.to_string(), v.1)).collect() },
            Def::Alias(to) => Shape::Alias(ty(to)),
        })
    }

    fn frame(&self, function: u64) -> Frame {
        let mut proto = self.told(function, know::symbol_at(self.image, function));
        let said = self.know.sigs.get(&function).is_some_and(|s| s.origin == Origin::User);
        let locals = self.know.locals.as_ref();
        let arguments = locals.map(|l| l.arguments(function)).unwrap_or_default();
        // The number of the argument that is there, if it is known, with the name and type.
        let known = locals.map(|l| l.slots(function)).unwrap_or_default().into_iter().map(|(at, name, ty)| (at, (arguments.iter().position(|a| a.0 == name), [name, ty])));
        let mut slots: BTreeMap<i32, (Option<usize>, [String; 2])> = known.collect();
        let mut mine = BTreeSet::new();
        for (&(_, at), (name, ty)) in self.know.slots.range((function, i32::MIN)..=(function, i32::MAX)) {
            // What the user leaves open stays as the debug information has it.
            for (old, new) in slots.entry(at).or_default().1.iter_mut().zip([name, ty]).filter(|s| !s.1.is_empty()) {
                old.clone_from(new);
            }
            if !name.is_empty() {
                mine.insert(at);
            }
        }
        let (mut vars, bare) = (vec![], proto.is_none());
        for (at, (known, [name, ty])) in slots.into_iter().filter(|s| !s.1.1[0].is_empty()) {
            let (word, ty) = (at / (self.bits() / 8) as i32, self.ty(&ty));
            // The room that x64 has for an argument is a place of its own, which may change or be of
            // another variable.
            let room = self.bits() == 64 && (1..=4).contains(&word);
            let param = known.or_else(|| self.argument(proto.as_ref()?, word.checked_sub(1)? as usize)).filter(|_| at > 0);
            match proto.as_mut().and_then(|p| p.params.get_mut(param?)) {
                Some(p) => {
                    if p.0.is_empty() || mine.contains(&at) && !room && !said {
                        p.0.clone_from(&name);
                    }
                    if room {
                        vars.push(Local { storage: Storage::Stack(at), name: if known.is_some() && !mine.contains(&at) { p.0.clone() } else { name }, ty });
                    }
                }
                // It is that of the argument, unless the argument has another one: then something else is there.
                None if room && bare => {
                    let own = [["RCX", "ECX", "CX", "CL"], ["RDX", "EDX", "DX", "DL"], ["R8", "R8D", "R8W", "R8B"], ["R9", "R9D", "R9W", "R9B"]][word as usize - 1];
                    let told = self.know.vars.get(&function).is_some_and(|v| v.iter().any(|v| matches!(&v.0, Storage::Register(r, 0) if own.contains(&&**r))));
                    vars.push(Local { storage: if told { Storage::Stack(at) } else { Storage::Register(own[0].into(), 0) }, name, ty: None });
                }
                // Without its head the decompiler finds out by itself what it takes there.
                None => vars.push(Local { storage: Storage::Stack(at), name, ty: ty.filter(|_| at <= 0 || !bare) }),
            }
        }
        for (storage, name, ty) in self.know.vars.get(&function).into_iter().flatten() {
            vars.push(Local { storage: storage.clone(), name: name.clone(), ty: self.ty(ty) });
        }
        // Each name stands for one variable, though the source may use it again in another block.
        let mut used: BTreeSet<String> = proto.iter().flat_map(|p| &p.params).map(|p| p.0.clone()).collect();
        for v in vars.iter_mut().filter(|v| !v.name.is_empty()) {
            let name = std::mem::take(&mut v.name);
            v.name = (0..).map(|n| if n == 0 { name.clone() } else { format!("{name}_{n}") }).find(|n| used.insert(n.clone())).unwrap_or_default();
        }
        let end = self.end(function);
        // What it was seen to take and return, or what else hexed guesses.
        let guess = self.know.sigs.get(&function).filter(|_| proto.is_none()).map(|s| self.proto(s));
        let calls = self.went.range(function..end).filter_map(|(&at, &to)| Some((at, self.function(to, know::symbol_at(self.image, to)).proto?))).collect();
        // One that never returns shows nothing, so it is taken for the usual.
        let habit = (proto.is_none() && self.image.arch == Arch::X86).then(|| self.shown(function, 0).unwrap_or(Habit { call: Call::Cdecl, pops: 0 }));
        Frame { proto, vars, notes: self.notes(function), guess, habit, calls, bases: self.bases(function) }
    }

    fn lead(&self, of: &str, at: i64, any: bool) -> Option<Lead> {
        let types = &self.know.types;
        let written = parse::expr(of, types).ok()?;
        let size = types.size_of(&written) as i64;
        let at = if any || !matches!(types.strip(&written), Type::Named(_)) { at.checked_rem_euclid(size)? } else { at };
        let (mut ty, mut at, mut field, mut nth, mut wide) = (written.clone(), u64::try_from(at).ok()?, String::new(), 0, true);
        loop {
            ty = match types.strip(&ty) {
                Type::Named(n) => {
                    let (Def::Struct(fields) | Def::Union(fields)) = &types.get(n)?.kind else { return None };
                    let f = fields.iter().find(|f| (f.offset as u64..f.offset as u64 + types.size_of(&f.ty)).contains(&at))?;
                    wide &= !n.ends_with("32");
                    at -= f.offset as u64;
                    // The only number whose meaning is its position.
                    if &**n == "IMAGE_DATA_DIRECTORY" && at == 0 && field == "DataDirectory" && f.offset == 0 {
                        field = String::new();
                        read::directory(types, nth as usize, wide)?
                    } else {
                        field = f.name.to_string();
                        f.ty.clone()
                    }
                }
                Type::Array(each, _) | Type::Counted(each, _) => {
                    let one = types.size_of(each).max(1);
                    (nth, at) = (at / one, at % one);
                    (**each).clone()
                }
                _ if at == 0 => break,
                _ => return None,
            };
        }
        let (to, module, size) = match types.strip(&ty) {
            Type::Pointer(to) => ((**to).clone(), false, types.ptr() as u32),
            // Of the DOS header, which is where the module begins.
            Type::Offset(Anchor::Module | Anchor::File, size, to) => ((**to).clone(), true, *size as u32),
            Type::Offset(Anchor::Struct, size, to) if of == "IMAGE_DOS_HEADER" => ((**to).clone(), true, *size as u32),
            Type::Offset(Anchor::Address, size, to) => ((**to).clone(), false, *size as u32),
            // From one neighbour to the next, if the way there is where that begins.
            Type::List(owner, link) => {
                let Def::Struct(fields) = &types.get(owner)?.kind else { return None };
                fields.iter().find(|f| f.name == *link && f.offset == 0)?;
                (Type::Named(owner.clone()), false, types.ptr() as u32)
            }
            Type::Prim(_) if !field.is_empty() => return Some(Lead { to: String::new(), ty: Ty::Void, plain: true, name: camel(&field), module: false, size: types.size_of(&ty) as u32 }),
            _ => return None,
        };
        let to = match types.strip(&to) {
            Type::Array(each, _) | Type::Counted(each, _) => (**each).clone(),
            Type::Prim(Prim::Void) => return None,
            _ => to,
        };
        let plain = !matches!(types.strip(&to), Type::Named(_));
        let name = match &to {
            Type::Named(n) if !plain => camel(n.trim_start_matches('_').trim_start_matches("IMAGE_").trim_end_matches(|c: char| c.is_ascii_digit())),
            _ if !field.is_empty() => camel(field.trim_start_matches("AddressOf")),
            Type::Function => "function".into(),
            Type::Prim(Prim::Char(_)) => "text".into(),
            _ => "values".into(),
        };
        let ty = if matches!(to, Type::Offset(_, 4, _)) { Ty::Named("DWORD".into()) } else { self::ty(&to) };
        Some(Lead { to: read::name(&to), ty, plain, name, module, size })
    }
}

/// `EXPORT_DIRECTORY` or `ExportDirectory` as `exportDirectory`.
fn camel(name: &str) -> String {
    let words = name.split('_').filter(|w| !w.is_empty());
    let loud = !name.contains(|c: char| c.is_lowercase());
    let mut out = String::new();
    for (i, w) in words.enumerate() {
        let mut c = w.chars();
        let first = c.next().unwrap_or_default();
        out.extend(if i == 0 { first.to_lowercase().collect::<Vec<_>>() } else { first.to_uppercase().collect() });
        out.extend(c.flat_map(|c| if loud { c.to_lowercase().collect::<Vec<_>>() } else { vec![c] }));
    }
    out
}

fn ty(t: &Type) -> Ty {
    match t {
        Type::Prim(p) => match *p {
            Prim::Int(n, true) | Prim::UnixTime(n) => Ty::Int(n),
            Prim::Int(n, false) | Prim::Hex(n) => Ty::Uint(n),
            Prim::Bool(1) => Ty::Bool,
            Prim::Bool(n) => Ty::Int(n),
            Prim::Float(n) => Ty::Float(n),
            Prim::Char(n) => Ty::Char(n),
            Prim::Guid => Ty::Array(Box::new(Ty::Uint(1)), 16),
            Prim::FileTime => Ty::Uint(8),
            Prim::Rva | Prim::FileOffset => Ty::Uint(4),
            Prim::Void => Ty::Void,
        },
        Type::Named(name) => Ty::Named(name.to_string()),
        Type::Pointer(to) => ty(to).to(),
        Type::Array(of, n) => Ty::Array(Box::new(ty(of)), *n),
        Type::Counted(of, _) => Ty::Array(Box::new(ty(of)), 0),
        Type::Function => Ty::Code,
        Type::Offset(_, size, _) => Ty::Uint(*size),
        Type::List(..) => Ty::Named("LIST_ENTRY".into()),
    }
}

/// Whether a function with this name never comes back.
fn ends(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "ExitProcess", "ExitThread", "FatalAppExitA", "FatalAppExitW", "FatalExit", "FreeLibraryAndExitThread", "KeBugCheck", "KeBugCheckEx", "RaiseFailFastException", "RtlExitUserProcess",
        "RtlExitUserThread", "RtlFailFast", "RtlRaiseStatus", "_CxxThrowException", "__CxxRethrowException", "__report_gsfailure", "__report_rangecheckfailure", "__std_terminate", "_exit", "_Exit",
        "_invalid_parameter_noinfo_noreturn", "_invoke_watson", "abort", "exit", "longjmp", "quick_exit", "terminate", "std::terminate", "__cxa_throw", "__cxa_rethrow", "__assert_fail", "__stack_chk_fail",
        "core::panicking::panic", "core::panicking::panic_fmt", "core::panicking::panic_bounds_check", "core::panicking::assert_failed", "core::option::unwrap_failed", "core::result::unwrap_failed",
    ];
    NAMES.contains(&name)
}
