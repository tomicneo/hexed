//! A library made byte by byte, never run, and what a run of it would report.
#![allow(dead_code)]
use hexed::{
    core::buffer::{Buffer, Snapshot},
    dbg::{Batch, Entry, Module, Spot, What, Writer, journal::Journal, moment::Moment},
    re::{
        evidence::Evidence,
        image::{self, Arch, Image, Section},
        know::Knowledge,
        seen::{Build, Folder, Store},
    },
};
use std::{path::PathBuf, sync::Arc};

pub const CODE_AT: u32 = 0x1000;
pub const DATA_AT: u32 = 0x3000;
pub const SIZE: u32 = 0x6000;
pub const LIKES: u64 = 0x1_8000_0000;

/// The function at 0x1000. Its instructions, by rva:
/// 1000 `mov rax, [rcx+18]`, 1004 `cmp eax, 5`, 1007 `call 1100`, 100C `mov rax, 180003000` (relocated),
/// 1016 `jne 1018`, 1018 `ret`.
pub const FUNCTION: &[u8] = &[
    0x48, 0x8B, 0x41, 0x18, 0x83, 0xF8, 0x05, 0xE8, 0xF4, 0, 0, 0, 0x48, 0xB8, 0, 0x30, 0, 0x80, 1, 0, 0, 0, 0x75, 0, 0xC3,
];

/// A DLL whose bytes lie in the file as they do in memory.
#[derive(Clone)]
pub struct Dll {
    pub name: &'static str,
    pub path: &'static str,
    /// As it is on disk.
    pub file: Vec<u8>,
    pub base: u64,
}

impl Dll {
    pub fn new(name: &'static str, stamp: u32, base: u64) -> Self {
        let mut f = vec![0u8; SIZE as usize];
        let mut put = |at: u32, b: &[u8]| f[at as usize..at as usize + b.len()].copy_from_slice(b);
        put(0, b"MZ");
        put(0x3C, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x84, &0x8664u16.to_le_bytes());
        put(0x86, &4u16.to_le_bytes());
        put(0x88, &stamp.to_le_bytes());
        put(0x94, &240u16.to_le_bytes());
        put(0x96, &0x2022u16.to_le_bytes());
        let optional = 0x98;
        put(optional, &0x20Bu16.to_le_bytes());
        put(optional + 24, &LIKES.to_le_bytes());
        put(optional + 32, &0x1000u32.to_le_bytes());
        put(optional + 36, &0x1000u32.to_le_bytes());
        put(optional + 56, &SIZE.to_le_bytes());
        put(optional + 60, &0x1000u32.to_le_bytes());
        put(optional + 68, &3u16.to_le_bytes());
        put(optional + 108, &16u32.to_le_bytes());
        put(optional + 112 + 3 * 8, &[0x4000u32.to_le_bytes(), 24u32.to_le_bytes()].concat());
        put(optional + 112 + 5 * 8, &[0x5000u32.to_le_bytes(), 12u32.to_le_bytes()].concat());
        let sections: [(&[u8], u32, u32, u32); 4] = [(b".text", CODE_AT, 0x2000, 0x6000_0020), (b".data", DATA_AT, 0x1000, 0xC000_0040), (b".pdata", 0x4000, 0x1000, 0x4000_0040), (b".reloc", 0x5000, 0x1000, 0x4200_0040)];
        for (i, (name, at, size, flags)) in sections.into_iter().enumerate() {
            let h = optional + 240 + i as u32 * 40;
            put(h, name);
            [size, at, size, at].iter().enumerate().for_each(|(k, v)| put(h + 8 + k as u32 * 4, &v.to_le_bytes()));
            put(h + 36, &flags.to_le_bytes());
        }
        put(CODE_AT, &[0x90; 0x2000]);
        put(CODE_AT, FUNCTION);
        put(0x4000, &[0x1000u32, 0x1019, 0, 0x1100, 0x1180, 0].map(u32::to_le_bytes).concat());
        // One field of 8 bytes, at 0x100E.
        put(0x5000, &[0x1000u32.to_le_bytes(), 12u32.to_le_bytes()].concat());
        put(0x5008, &(10u16 << 12 | 0x00E).to_le_bytes());
        Self { name, path: "C:/work/", file: f, base }
    }

    pub fn patched(mut self, at: u32, b: &[u8]) -> Self {
        self.file[at as usize..at as usize + b.len()].copy_from_slice(b);
        self
    }

    /// As the loader leaves it.
    pub fn memory(&self) -> Vec<u8> {
        let mut m = self.file.clone();
        let field = u64::from_le_bytes(m[0x100E..0x1016].try_into().unwrap());
        m[0x100E..0x1016].copy_from_slice(&field.wrapping_add(self.base.wrapping_sub(LIKES)).to_le_bytes());
        m
    }

    pub fn build(&self) -> Build {
        image::build(&|at, out| read(&self.file, at, out)).unwrap()
    }

    pub fn module(&self) -> Module {
        Module { name: self.name.into(), path: PathBuf::from(format!("{}{}", self.path, self.name)), base: self.base, size: SIZE as u64, build: Some(self.build()) }
    }
}

pub fn read(d: &[u8], at: u64, out: &mut [u8]) -> usize {
    let d = d.get(at as usize..).unwrap_or_default();
    let n = d.len().min(out.len());
    out[..n].copy_from_slice(&d[..n]);
    n
}

pub fn at(module: u16, offset: u32) -> Spot {
    Spot { module, offset: offset as u64 }
}

pub const HEAP: u64 = 0x5000_0000;

/// Hand a batch over as `Debugger::observe` does.
pub fn fold_round(store: &mut Store, loaded: &[&Dll], round: (u32, &str), b: Batch) -> Vec<Build> {
    let modules: Vec<Module> = loaded.iter().map(|d| d.module()).collect();
    let memory: Vec<(u64, Vec<u8>)> = loaded.iter().map(|d| (d.base, d.memory())).collect();
    let folder = Folder {
        modules: &modules,
        regions: &[],
        round,
        recorded: false,
        bytes: &|va, out| memory.iter().find(|m| (m.0..m.0 + SIZE as u64).contains(&va)).map_or(0, |m| read(&m.1, va - m.0, out)),
        failed: &|name, value| name == "CreateFileW" && value == u64::MAX,
        field: &|e| (e.at.offset == 0x1100).then(|| ("Player".into(), 0x18)),
        block: &|va| (HEAP..HEAP + 0x40).contains(&va).then_some((HEAP, 0x40)),
    };
    store.fold(&b, &folder)
}

pub fn fold(store: &mut Store, loaded: &[&Dll], entries: Vec<Entry>) -> Vec<Build> {
    fold_round(store, loaded, (0, ""), Batch { entries, ..Default::default() })
}

pub fn branch(seq: u64, offset: u32, taken: bool) -> Entry {
    Entry::of(seq, at(0, offset), What::Branch { taken })
}

pub fn went(seq: u64, offset: u32, to: Spot, name: Option<&str>) -> Entry {
    Entry::of(seq, at(0, offset), What::Went { to, name: name.map(Into::into) })
}

pub fn access(seq: u64, offset: u32, address: u64, to: Option<Spot>) -> What {
    let _ = (seq, offset);
    What::Access { write: true, size: 4, address, to, base: Some((1, 0x18)), frame: None, old: None, new: 0, writer: Writer::Known }
}

/// What a document about these bytes knows.
pub struct Shown {
    pub image: Arc<Image>,
    pub snap: Snapshot,
    pub know: Knowledge,
    pub journal: Journal,
    pub modules: Vec<Module>,
}

impl Shown {
    pub fn file(d: &Dll) -> Self {
        Self { image: Arc::new(image::parse(&d.file).unwrap()), snap: Buffer::from_vec(d.file.clone()).snapshot(), know: Knowledge::default(), journal: Journal::default(), modules: vec![] }
    }

    /// The memory of a program, whose parts lie one after another.
    pub fn memory(loaded: &[&Dll]) -> Self {
        let part = |(i, d): (usize, &&Dll)| {
            let of = |at: u32, size: u32, exec| Section { offset: i as u64 * SIZE as u64 + at as u64, size: size as u64, va: d.base + at as u64, vsize: size as u64, exec, ..Default::default() };
            [of(0, 0x1000, false), of(0x1000, 0x2000, true), of(0x3000, 0x3000, false)]
        };
        let sections = loaded.iter().enumerate().flat_map(part).collect();
        let bytes = loaded.iter().flat_map(|d| d.memory()).collect();
        Self {
            image: Arc::new(Image::live(Arch::X64, 0, None, sections, vec![])),
            snap: Buffer::from_vec(bytes).snapshot(),
            know: Knowledge::default(),
            journal: Journal::default(),
            modules: loaded.iter().map(|d| d.module()).collect(),
        }
    }

    pub fn ask<'a>(&'a self, store: &'a Store) -> Evidence<'a> {
        Evidence { know: &self.know, image: Some(&self.image), snap: &self.snap, slide: 0, moment: None::<&Moment>, modules: &self.modules, journal: &self.journal, recording: None, store }
    }
}
