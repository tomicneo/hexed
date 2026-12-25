//! A running program's memory, laid out as one document.
//!
//! Committed regions are placed one after another in address order. The resulting `Image`
//! has a section for each, so pointers, names and types work the same as in a file.
use super::{Module, Region, RegionKind, SharedMemory, View};
use crate::{
    core::{buffer::Snapshot, lazy::Lazy},
    re::{
        image::{Image, Section, Symbol},
        know::Facts,
        types::Mark,
        version::Differences,
    },
};
use std::{io, ops::Range, sync::Arc};

/// Where each region sits in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Document offset and region, in order of both.
    parts: Vec<(u64, Region)>,
    pub len: u64,
}

impl Layout {
    pub fn new(regions: &[Region]) -> Self {
        let mut l = Self::default();
        for r in regions.iter().filter(|r| r.read && !r.guard && r.range.end > r.range.start) {
            l.parts.push((l.len, r.clone()));
            l.len += r.range.end - r.range.start;
        }
        l
    }

    /// Document offset and region, in order of both.
    pub fn parts(&self) -> &[(u64, Region)] {
        &self.parts
    }

    pub fn offset(&self, va: u64) -> Option<u64> {
        let i = self.parts.partition_point(|p| p.1.range.end <= va);
        let (o, r) = self.parts.get(i)?;
        r.range.contains(&va).then(|| o + (va - r.range.start))
    }

    pub fn address(&self, offset: u64) -> Option<u64> {
        self.part(offset).map(|(o, r)| r.range.start + (offset - o))
    }

    pub fn region(&self, offset: u64) -> Option<&Region> {
        self.part(offset).map(|p| &p.1)
    }

    fn part(&self, offset: u64) -> Option<&(u64, Region)> {
        let i = self.parts.partition_point(|p| p.0 <= offset).checked_sub(1)?;
        self.parts.get(i).filter(|(o, r)| offset - o < r.range.end - r.range.start)
    }

    /// Parts of a document range and the addresses they show.
    fn split(&self, range: Range<u64>) -> impl Iterator<Item = (Range<u64>, u64)> {
        let i = self.parts.partition_point(|p| p.0 <= range.start).saturating_sub(1);
        self.parts[i..].iter().take_while(move |p| p.0 < range.end).filter_map(move |(o, r)| {
            let s = range.start.max(*o);
            let e = range.end.min(o + (r.range.end - r.range.start));
            (s < e).then(|| (s..e, r.range.start + (s - o)))
        })
    }

    /// The document's bytes, read from the program as they are looked at.
    pub fn bytes(self: &Arc<Self>, memory: SharedMemory) -> io::Result<Lazy> {
        let layout = self.clone();
        Lazy::new(self.len, move |offset, out| {
            for (r, va) in layout.split(offset..offset + out.len() as u64) {
                memory.read(va, &mut out[(r.start - offset) as usize..(r.end - offset) as usize]);
            }
        })
    }
}

/// What is known about a module from its file on disk.
#[derive(Clone)]
pub struct ModuleFacts {
    /// The file itself, to compare the module with.
    pub snap: Snapshot,
    pub image: Arc<Image>,
    pub facts: Arc<Facts>,
}

/// A loaded module whose file is known. `differs` is empty until somebody has compared the two.
pub struct Known {
    pub module: Module,
    pub file: ModuleFacts,
    pub differs: Arc<Differences>,
}

impl Known {
    /// From an address of the file to one of the program.
    fn slide(&self) -> u64 {
        self.module.base.wrapping_sub(self.file.image.base)
    }
    /// Whether the bytes at an address of the file are still those of the file.
    fn holds(&self, va: u64) -> bool {
        !u32::try_from(va.wrapping_sub(self.file.image.base)).is_ok_and(|rva| self.differs.theirs_at(rva))
    }
}

fn title(r: &Region, module: Option<&Module>) -> String {
    match (r.kind, module) {
        (_, Some(m)) => m.name.clone(),
        (RegionKind::Stack, _) => "stack".into(),
        (RegionKind::Heap, _) => "heap".into(),
        (RegionKind::Mapped, _) => "mapped file".into(),
        _ => "memory".into(),
    }
}

/// Describe the program's memory. `known` pairs loaded modules with what their files say, which is
/// not lent to bytes that differ.
pub fn image(view: &View, layout: &Layout, known: &[Known]) -> Image {
    let sections = layout
        .parts
        .iter()
        .map(|(offset, r)| {
            let size = r.range.end - r.range.start;
            Section { name: title(r, view.module_at(r.range.start)), offset: *offset, size, va: r.range.start, vsize: size, read: r.read, write: r.write, exec: r.exec }
        })
        .collect();
    let (mut symbols, mut unnamed): (Vec<Symbol>, _) = (vec![], vec![]);
    for k in known {
        let (slide, file) = (k.slide(), &k.file);
        let of_file = file.image.symbols.iter().chain(&file.facts.debug.symbols).chain(&file.facts.found.symbols);
        symbols.extend(of_file.filter(|s| s.va != 0 && k.holds(s.va)).map(|s| Symbol { va: s.va.wrapping_add(slide), ..s.clone() }));
        unnamed.extend(file.image.unnamed().filter(|n| k.holds(n.0)).map(|n| (n.0.wrapping_add(slide), n.1.clone())));
    }
    let main = view.main();
    let entry = known.iter().find(|k| main.is_some_and(|x| x.base == k.module.base)).and_then(|k| Some(k.file.image.entry?.wrapping_add(k.slide())));
    Image::live(view.arch, main.map_or(0, |m| m.base), entry, sections, symbols).with_unnamed(unnamed)
}

/// Marks, notes and starts of functions from the modules' files, moved to where they are in memory.
pub fn facts(layout: &Layout, known: &[Known]) -> Facts {
    let (mut out, mut starts) = (Facts::default(), vec![]);
    for k in known {
        let (slide, file) = (k.slide(), &k.file);
        let to = |offset: u64| layout.offset(file.image.offset_to_va(offset).filter(|va| k.holds(*va))?.wrapping_add(slide));
        let marks = file.facts.marks.iter().chain(&file.facts.debug.marks).chain(&file.facts.found.marks);
        out.found.marks.extend(marks.filter_map(|x| {
            let start = to(x.range.start)?;
            Some(Mark { range: start..start + (x.range.end - x.range.start), ..x.clone() })
        }));
        out.found.notes.extend(file.facts.found.notes.iter().filter_map(|(o, t)| Some((to(*o)?, t.clone()))));
        out.debug.types = out.debug.types.or_else(|| file.facts.debug.types.clone());
        starts.extend(file.facts.starts.iter().filter(|va| k.holds(**va)).map(|va| va.wrapping_add(slide)));
    }
    starts.sort_unstable();
    out.starts = starts.into();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dbg::Memory, re::image::Arch};

    struct Fake;
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            out.iter_mut().enumerate().for_each(|(i, b)| *b = ((va + i as u64) >> 4) as u8);
            out.len()
        }
    }

    fn region(range: Range<u64>, read: bool) -> Region {
        Region { range, kind: RegionKind::Private, read, write: true, exec: false, guard: false }
    }

    #[test]
    fn addresses_and_offsets_agree_across_gaps() {
        let regions = [region(0x1000..0x3000, true), region(0x8000..0x9000, false), region(0x7FF0_0000..0x7FF0_1000, true)];
        let l = Arc::new(Layout::new(&regions));
        assert_eq!(l.len, 0x3000);
        assert_eq!((l.offset(0x1000), l.offset(0x2FFF), l.offset(0x3000), l.offset(0x8000), l.offset(0x7FF0_0010)), (Some(0), Some(0x1FFF), None, None, Some(0x2010)));
        for o in (0..l.len).step_by(97) {
            assert_eq!(l.offset(l.address(o).unwrap()), Some(o));
        }
        assert_eq!(l.address(l.len), None);
        // One request that spans the gap reads both sides from the right place.
        let b = l.bytes(Arc::new(Fake)).unwrap();
        let got = b.get(0x1FF0..0x2020);
        assert_eq!((got[0], got[0x10], got[0x20]), (0xFF, 0x00, 0x01));
        assert!((0..l.len).step_by(61).all(|o| b.get(o as usize..o as usize + 1)[0] == (l.address(o).unwrap() >> 4) as u8));
    }

    #[test]
    fn image_follows_pointers() {
        let v = View { regions: vec![region(0x1000..0x2000, true), region(0x10000..0x11000, true)].into(), arch: Arch::X64, ..Default::default() };
        let l = Layout::new(&v.regions);
        let i = image(&v, &l, &[]);
        assert_eq!(i.va_to_offset(0x10008), Some(0x1008));
        assert_eq!(i.offset_to_va(0x1008), Some(0x10008));
    }

    /// A library is run by a program of Windows, which is not what this is about.
    #[test]
    fn a_library_is_what_the_image_is_about() {
        let module = |name: &str, base| Module { name: name.into(), path: format!("C:/samples/{name}").into(), base, size: 0x1000, ..Default::default() };
        let modules = [module("rundll32.exe", 0x10000), module("own.dll", 0x20000)];
        let known = modules.clone().map(|module| {
            let image = Image::live(Arch::X64, 0x40_0000, Some(0x40_0123), vec![], vec![]).into();
            Known { module, file: ModuleFacts { snap: Snapshot::from_vec(vec![]), image, facts: Default::default() }, differs: Arc::default() }
        });
        let of = |program: &str| {
            let v = View { program: program.into(), modules: modules.to_vec().into(), ..Default::default() };
            let i = image(&v, &Layout::default(), &known);
            (i.base, i.entry)
        };
        assert_eq!(of("C:/samples/OWN.dll"), (0x20000, Some(0x20123)));
        assert_eq!(of("C:/samples/rundll32.exe"), (0x10000, Some(0x10123)));
        assert_eq!(of(""), (0x10000, Some(0x10123)));
    }

    /// Code that was unpacked over the file's own must not get its names.
    #[test]
    fn names_are_not_lent_to_bytes_that_differ() {
        let module = Module { name: "a.exe".into(), base: 0x10000, size: 0x1000, ..Default::default() };
        let v = View { regions: vec![region(0x10000..0x11000, true)].into(), modules: vec![module.clone()].into(), arch: Arch::X64, ..Default::default() };
        let section = Section { name: ".text".into(), offset: 0, size: 0x1000, va: 0x40_0000, vsize: 0x1000, read: true, write: false, exec: true };
        let symbol = |name: &str, va| Symbol { name: name.into(), va, ..Default::default() };
        let file = Image::live(Arch::X64, 0x40_0000, None, vec![section], vec![symbol("kept", 0x40_0010), symbol("gone", 0x40_0020)]);
        let found = Facts { found: crate::re::sym::Found { notes: vec![(0x10, "kept".into()), (0x24, "gone".into())], ..Default::default() }, ..Default::default() };
        let mut known = [Known { module, file: ModuleFacts { snap: Snapshot::from_vec(vec![]), image: file.into(), facts: found.into() }, differs: Arc::default() }];
        let l = Layout::new(&v.regions);
        let names = |k: &[Known]| image(&v, &l, k).symbols.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(&known), facts(&l, &known).found.notes.len()), (vec!["kept".to_string(), "gone".into()], 2));
        known[0].differs = Arc::new(Differences { theirs: vec![0..4, 0x20..0x28], ..Default::default() });
        assert_eq!((names(&known), facts(&l, &known).found.notes.len()), (vec!["kept".to_string()], 1));
    }
}
