//! Types that no Windows header declares: other executable formats and the C++ runtime.
use super::*;
use std::sync::OnceLock;

const fn int(n: u8) -> Type {
    Type::Prim(Prim::Int(n, false))
}
const fn signed(n: u8) -> Type {
    Type::Prim(Prim::Int(n, true))
}
const fn hex(n: u8) -> Type {
    Type::Prim(Prim::Hex(n))
}

/// A number of `size` bytes that counts from the start of the file, in formats that use nothing else.
fn file(size: u8, to: Type) -> Type {
    Type::Offset(Anchor::File, size, Box::new(to))
}
fn many(of: Type, count: &str) -> Type {
    Type::Counted(Box::new(of), count.into())
}
fn chars(n: u64) -> Type {
    array(Type::Prim(Prim::Char(1)), n)
}
fn to(t: Type) -> Type {
    Type::Pointer(Box::new(t))
}

/// Lays fields out in order. With `pack`, nothing is aligned beyond that.
fn put(lib: &mut TypeLib, name: &str, pack: u32, fields: Vec<(&str, Type)>) {
    let (mut at, mut most, mut out) = (0u32, 1, vec![]);
    for (n, ty) in fields {
        let (size, align) = shape(lib, &ty);
        let align = align.min(pack).max(1);
        at = at.next_multiple_of(align);
        out.push(Field { name: n.into(), ty, offset: at, bits: None });
        at += size;
        most = most.max(align);
    }
    lib.insert(Def { name: name.into(), kind: Kind::Struct(out), size: at.next_multiple_of(most), align: most });
}

fn shape(lib: &TypeLib, ty: &Type) -> (u32, u32) {
    match ty {
        Type::Prim(Prim::Guid) => (16, 4),
        Type::Prim(p) => (p.size() as u32, p.size() as u32),
        Type::Pointer(_) => (lib.ptr as u32, lib.ptr as u32),
        Type::Array(t, n) => {
            let (s, a) = shape(lib, t);
            (s * n, a)
        }
        Type::Named(n) => lib.get(n).map_or((0, 1), |d| (d.size, d.align)),
        Type::Offset(_, size, _) => (*size as u32, *size as u32),
        Type::List(..) => (2 * lib.ptr as u32, lib.ptr as u32),
        Type::Counted(t, _) => (0, shape(lib, t).1),
        Type::Function => (0, 1),
    }
}

/// Types the marks made here refer to and no SDK header has. Goes last, so that others win.
pub fn lib(ptr: u8) -> Arc<TypeLib> {
    static LIBS: OnceLock<[Arc<TypeLib>; 2]> = OnceLock::new();
    LIBS.get_or_init(|| [Arc::new(build(4)), Arc::new(build(8))])[(ptr == 8) as usize].clone()
}

fn build(ptr: u8) -> TypeLib {
    let mut lib = TypeLib::new("Formats", ptr);
    let l = &mut lib;
    pe(l);
    cxx(l);
    elf(l);
    mach(l);
    lib
}

fn pe(l: &mut TypeLib) {
    put(l, "CV_INFO_PDB70", 4, vec![("CvSignature", chars(4)), ("Signature", Type::Prim(Prim::Guid)), ("Age", int(4)), ("PdbFileName", chars(1))]);
    put(l, "RICH_ENTRY", 4, vec![("Build", int(2)), ("Product", int(2)), ("Count", int(4))]);
    put(l, "GUARD_FUNCTION_ENTRY", 1, vec![("Function", Type::rva(Type::Function)), ("Flags", hex(1))]);
    put(l, "GRPICONDIR", 2, vec![("idReserved", int(2)), ("idType", int(2)), ("idCount", int(2))]);
    let entry = vec![("bWidth", int(1)), ("bHeight", int(1)), ("bColorCount", int(1)), ("bReserved", int(1)), ("wPlanes", int(2)), ("wBitCount", int(2)), ("dwBytesInRes", int(4)), ("nId", int(2))];
    put(l, "GRPICONDIRENTRY", 2, entry);
    put(l, "METADATA_ROOT", 4, vec![("Signature", chars(4)), ("MajorVersion", int(2)), ("MinorVersion", int(2)), ("Reserved", int(4)), ("Length", int(4)), ("Version", chars(12))]);
}

fn cxx(l: &mut TypeLib) {
    let wide = l.ptr == 8;
    // 64-bit images store 32-bit offsets from their base where 32-bit ones store pointers.
    let lead = |t: Type| if wide { Type::rva(t) } else { to(t) };
    let link = |t: &str| lead(named(t));
    let word = || int(l.ptr);
    let string = |unit: u8| vec![("_Bx", array(Type::Prim(Prim::Char(unit)), 16 / unit as u64)), ("_Mysize", word()), ("_Myres", word())];
    let (narrow, broad) = (string(1), string(2));
    let mut locator = vec![("signature", int(4)), ("offset", int(4)), ("cdOffset", int(4)), ("pTypeDescriptor", link("_TypeDescriptor")), ("pClassDescriptor", link("_RTTIClassHierarchyDescriptor"))];
    if wide {
        locator.push(("pSelf", link("_RTTICompleteObjectLocator")));
    }
    let mut info = vec![("magicNumber", hex(4)), ("maxState", signed(4)), ("dispUnwindMap", lead(many(named("UnwindMapEntry"), "maxState"))), ("nTryBlocks", int(4)), ("dispTryBlockMap", lead(many(named("TryBlockMapEntry"), "nTryBlocks"))), ("nIPMapEntries", int(4)), ("dispIPtoStateMap", lead(many(named("IpToStateMapEntry"), "nIPMapEntries")))];
    if wide {
        info.push(("dispUwindHelp", signed(4)));
    }
    info.extend([("dispESTypeList", lead(Type::Prim(Prim::Void))), ("EHFlags", hex(4))]);
    let hierarchy = vec![("signature", int(4)), ("attributes", hex(4)), ("numBaseClasses", int(4)), ("pBaseClassArray", lead(many(link("_RTTIBaseClassDescriptor"), "numBaseClasses")))];
    let base = vec![("pTypeDescriptor", link("_TypeDescriptor")), ("numContainedBases", int(4)), ("mdisp", signed(4)), ("pdisp", signed(4)), ("vdisp", signed(4)), ("attributes", hex(4)), ("pClassDescriptor", link("_RTTIClassHierarchyDescriptor"))];
    put(l, "std::string", 8, narrow);
    put(l, "std::wstring", 8, broad);
    let void = || to(Type::Prim(Prim::Void));
    put(l, "std::vector", 8, vec![("_Myfirst", void()), ("_Mylast", void()), ("_Myend", void())]);
    put(l, "_TypeDescriptor", 8, vec![("pVFTable", to(void())), ("spare", void()), ("name", chars(1))]);
    put(l, "_RTTICompleteObjectLocator", 8, locator);
    put(l, "_RTTIClassHierarchyDescriptor", 8, hierarchy);
    put(l, "_RTTIBaseClassDescriptor", 8, base);
    put(l, "FuncInfo", 8, info);
}

fn elf(l: &mut TypeLib) {
    for (p, w) in [("Elf32_", 4u8), ("Elf64_", 8)] {
        let mut add = |n: &str, f: Vec<(&str, Type)>| put(l, &format!("{p}{n}"), 8, f);
        let head = vec![("e_ident", array(hex(1), 16)), ("e_type", int(2)), ("e_machine", int(2)), ("e_version", int(4)), ("e_entry", Type::Offset(Anchor::Address, w, Box::new(Type::Function))), ("e_phoff", file(w, many(named(&format!("{p}Phdr")), "e_phnum"))), ("e_shoff", file(w, many(named(&format!("{p}Shdr")), "e_shnum"))), ("e_flags", hex(4))];
        let tail = ["e_ehsize", "e_phentsize", "e_phnum", "e_shentsize", "e_shnum", "e_shstrndx"].map(|n| (n, int(2)));
        add("Ehdr", head.into_iter().chain(tail).collect());
        let mut phdr = vec![("p_type", hex(4)), ("p_offset", file(w, many(hex(1), "p_filesz"))), ("p_vaddr", hex(w)), ("p_paddr", hex(w)), ("p_filesz", hex(w)), ("p_memsz", hex(w)), ("p_align", hex(w))];
        phdr.insert(if w == 8 { 1 } else { 6 }, ("p_flags", hex(4)));
        add("Phdr", phdr);
        add("Shdr", vec![("sh_name", int(4)), ("sh_type", hex(4)), ("sh_flags", hex(w)), ("sh_addr", hex(w)), ("sh_offset", file(w, many(hex(1), "sh_size"))), ("sh_size", hex(w)), ("sh_link", int(4)), ("sh_info", int(4)), ("sh_addralign", int(w)), ("sh_entsize", int(w))]);
        let (value, info) = ([("st_value", hex(w)), ("st_size", int(w))], [("st_info", hex(1)), ("st_other", hex(1)), ("st_shndx", int(2))]);
        let name = [("st_name", int(4))];
        add("Sym", if w == 8 { name.into_iter().chain(info).chain(value).collect() } else { name.into_iter().chain(value).chain(info).collect() });
        add("Dyn", vec![("d_tag", hex(w)), ("d_val", hex(w))]);
        add("Rel", vec![("r_offset", hex(w)), ("r_info", hex(w))]);
        add("Rela", vec![("r_offset", hex(w)), ("r_info", hex(w)), ("r_addend", signed(w))]);
        add("Nhdr", vec![("n_namesz", int(4)), ("n_descsz", int(4)), ("n_type", int(4))]);
    }
}

fn mach(l: &mut TypeLib) {
    let cmd = || vec![("cmd", hex(4)), ("cmdsize", int(4))];
    let head = || vec![("magic", hex(4)), ("cputype", hex(4)), ("cpusubtype", hex(4)), ("filetype", int(4)), ("ncmds", int(4)), ("sizeofcmds", int(4)), ("flags", hex(4))];
    put(l, "mach_header", 8, head());
    put(l, "mach_header_64", 8, head().into_iter().chain([("reserved", int(4))]).collect());
    put(l, "load_command", 8, cmd());
    for (s, w) in [("", 4u8), ("_64", 8)] {
        let seg = [("segname", chars(16)), ("vmaddr", hex(w)), ("vmsize", hex(w)), ("fileoff", hex(w)), ("filesize", hex(w)), ("maxprot", hex(4)), ("initprot", hex(4)), ("nsects", int(4)), ("flags", hex(4))];
        put(l, &format!("segment_command{s}"), 8, cmd().into_iter().chain(seg).collect());
        let mut sect = vec![("sectname", chars(16)), ("segname", chars(16)), ("addr", hex(w)), ("size", hex(w)), ("offset", hex(4)), ("align", int(4)), ("reloff", hex(4)), ("nreloc", int(4)), ("flags", hex(4)), ("reserved1", int(4)), ("reserved2", int(4))];
        if w == 8 {
            sect.push(("reserved3", int(4)));
        }
        put(l, &format!("section{s}"), 8, sect);
        put(l, if w == 8 { "nlist_64" } else { "nlist" }, 8, vec![("n_strx", int(4)), ("n_type", hex(1)), ("n_sect", int(1)), ("n_desc", hex(2)), ("n_value", hex(w))]);
    }
    put(l, "symtab_command", 8, cmd().into_iter().chain([("symoff", hex(4)), ("nsyms", int(4)), ("stroff", hex(4)), ("strsize", int(4))]).collect());
    put(l, "uuid_command", 8, cmd().into_iter().chain([("uuid", array(hex(1), 16))]).collect());
    put(l, "linkedit_data_command", 8, cmd().into_iter().chain([("dataoff", hex(4)), ("datasize", int(4))]).collect());
    put(l, "entry_point_command", 8, cmd().into_iter().chain([("entryoff", hex(8)), ("stacksize", int(8))]).collect());
    put(l, "dylib_command", 8, cmd().into_iter().chain([("name", int(4)), ("timestamp", Type::Prim(Prim::UnixTime(4))), ("current_version", hex(4)), ("compatibility_version", hex(4))]).collect());
}
