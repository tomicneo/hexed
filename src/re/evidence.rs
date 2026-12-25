//! Everything that is known about a place, for whoever explains something: remarks, the card,
//! the next line in words, the story. Read only, and it works without a program too: then there
//! is no moment, and only the file and what was `seen` speak.
//!
//! `ui/look.rs::Look::on` makes one for a document.
use super::{
    call::{self, Sig},
    eval::Naming,
    image::Image,
    know::{self, Knowledge},
    seen::{Build, Code, Marked, Print, Seen, Store},
    types::{Type, read},
};
use crate::{
    core::buffer::Snapshot,
    dbg::{
        Module, Spot,
        journal::{Journal, Samples},
        moment::Moment,
        recording::Recording,
    },
};
use std::sync::Arc;

/// Addresses are those of the document asked about, except in `Naming`, which is asked about what the
/// program has in its registers and memory.
#[derive(Clone, Copy)]
pub struct Evidence<'a> {
    pub know: &'a Knowledge,
    pub image: Option<&'a Arc<Image>>,
    /// Bytes of the document.
    pub snap: &'a Snapshot,
    /// Added to an address of the document to find it in the program.
    pub slide: u64,
    pub moment: Option<&'a Moment>,
    /// Of the program, if it has anything to do with the document.
    pub modules: &'a [Module],
    pub journal: &'a Journal,
    pub recording: Option<&'a Recording>,
    pub store: &'a Store,
}

impl<'a> Evidence<'a> {
    /// What was seen at an instruction, unless its bytes are not those it was seen on.
    pub fn code(&self, va: u64) -> Option<(&'a Seen, &'a Code)> {
        self.fact(va, |s, rva| s.code.get(&rva), |c| &c.print)
    }

    /// Whether a function or block ran.
    pub fn marked(&self, va: u64) -> Option<(&'a Seen, &'a Marked)> {
        self.fact(va, |s, rva| s.marks.get(&rva), |m| &m.print)
    }

    fn fact<T>(&self, va: u64, get: impl Fn(&'a Seen, u32) -> Option<&'a T>, print: impl Fn(&T) -> &Print) -> Option<(&'a Seen, &'a T)> {
        let (build, base) = self.home(va)?;
        let rva = u32::try_from(va.checked_sub(base)?).ok()?;
        let seen = self.store.get(build)?;
        let fact = get(seen, rva)?;
        self.store.holds(build, rva, print(fact), base, &|rva, out| self.bytes(base.wrapping_add(rva), out)).then_some((seen, fact))
    }

    /// Whether the code around a fact of `code` or `marked` is as it was too. If not, the fact is
    /// "seen before the code around it was changed". Reads the function, so not for every row.
    pub fn undisturbed(&self, va: u64, print: &Print) -> bool {
        self.home(va).is_some_and(|(build, base)| {
            let rva = va.wrapping_sub(base) as u32;
            self.store.undisturbed(build, rva, print, base, &|rva, out| self.bytes(base.wrapping_add(rva), out))
        })
    }

    /// Where a target or datum of `seen` is, with `build` as in `To` and `Data::Module`. `None` unless
    /// that very build is here: an rva means nothing in another one, and only the name kept says more.
    pub fn address(&self, seen: &Seen, build: u16, rva: u32) -> Option<u64> {
        let build = seen.of(build)?;
        let base = match self.image.and_then(|i| Some((i.build.as_ref()?, i.base))) {
            Some((own, base)) if own == build => base,
            _ => self.modules.iter().find(|m| m.build.as_ref() == Some(build))?.base.wrapping_sub(self.slide),
        };
        Some(base.wrapping_add(rva as u64))
    }

    /// The build a place belongs to, and where that begins.
    fn home(&self, va: u64) -> Option<(&'a Build, u64)> {
        let image = self.image?;
        if let Some(b) = &image.build {
            return Some((b, image.base));
        }
        let m = self.modules.iter().find(|m| va.wrapping_add(self.slide).checked_sub(m.base).is_some_and(|d| d < m.size))?;
        Some((m.build.as_ref()?, m.base.wrapping_sub(self.slide)))
    }

    fn bytes(&self, va: u64, out: &mut [u8]) -> usize {
        self.image.map_or(0, |i| bytes(i, self.snap, va, out))
    }

    /// Whether the function or block that begins here ran. `Some(false)` only if a complete round
    /// watched it, `None` when nothing can be said.
    pub fn ran(&self, va: u64) -> Option<bool> {
        let (seen, m) = self.marked(va)?;
        if m.ran != 0 { Some(true) } else { seen.did_not_run(m).then_some(false) }
    }

    /// The last calls made or values logged here, in this session.
    pub fn samples(&self, va: u64) -> Option<&'a Samples> {
        let at = match self.home(va) {
            // By build, since an address of the file may be that of something else in the program.
            Some((build, base)) => Spot { module: self.journal.modules.iter().rposition(|m| m.build.as_ref() == Some(build))? as u16, offset: va.wrapping_sub(base) },
            None if self.modules.is_empty() => return None,
            None => self.journal.spot(va.wrapping_add(self.slide)),
        };
        self.journal.samples(at)
    }

    /// Name and type of a stack slot of the function at `va`, `sp` counted from its entry.
    pub fn slot(&self, va: u64, sp: i32) -> Option<(String, String)> {
        self.know.slots.get(&(va, sp)).cloned().or_else(|| {
            let known = self.know.locals.as_ref()?.slots(va);
            known.into_iter().find(|s| s.0 == sp).map(|s| (s.1, s.2))
        })
    }

    /// What an address is in the object around it, such as `Player.health`, if the type of that is known.
    pub fn member(&self, va: u64) -> Option<String> {
        let at = self.image?.va_to_offset(va.wrapping_sub(self.slide))?;
        let m = self.know.marks.innermost(at)?;
        self.part(&m.ty, m.range.start, at)
    }

    /// The same for something of this type that begins at `from`.
    fn part(&self, ty: &Type, from: u64, at: u64) -> Option<String> {
        let Type::Named(name) = ty else { return None };
        let p = read::place(&self.know.types, ty, from, at)?;
        Some(format!("{name}{}{}", if p.path.starts_with(['.', '[']) { "" } else { "." }, p.path)).filter(|_| !p.path.is_empty())
    }

    pub fn bits(&self) -> u32 {
        self.image.map_or(64, |i| i.arch.ptr_size() as u32 * 8)
    }
}

/// Bytes of a document by address, across the borders of sections. Returns how many there were.
pub fn bytes(image: &Image, snap: &Snapshot, va: u64, out: &mut [u8]) -> usize {
    let mut n = 0;
    while n < out.len() {
        let Some(at) = image.va_to_offset(va.wrapping_add(n as u64)) else { break };
        let end = image.section_at(at).map_or(at + 1, |s| s.offset + s.size);
        let part = snap.slice(at..end.min(at + (out.len() - n) as u64));
        if part.is_empty() {
            break;
        }
        out[n..n + part.len()].copy_from_slice(&part);
        n += part.len();
    }
    n
}

impl Naming for Evidence<'_> {
    fn name(&self, va: u64) -> Option<String> {
        self.image.and_then(|i| i.locate(va.wrapping_sub(self.slide))).or_else(|| {
            let m = self.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size))?;
            Some(format!("{}+{:X}", m.name, va - m.base))
        })
    }
    fn field(&self, ip: u64, base: u8, disp: i64) -> Option<String> {
        let name = self.know.held(ip.wrapping_sub(self.slide), base)?;
        self.part(&Type::Named(name.into()), 0, u64::try_from(disp).ok()?)
    }
    fn sig(&self, va: u64) -> Option<Arc<Sig>> {
        let va = va.wrapping_sub(self.slide);
        self.know.sigs.get(&va).cloned().or_else(|| {
            let s = know::symbol_at(self.image?, va)?;
            know::described(s, &self.know.types, self.bits()).or_else(|| call::windows(&s.name, self.bits())).map(Arc::new)
        })
    }
}
