//! Windows types and constants.
//!
//! The types are C source, read by our own parser once per pointer size. `sdk.h`, `km.h`, `flags.h`,
//! `codes.txt` and `guids.txt` were condensed from the headers of Windows SDK 10.0.28000; `nt.h`,
//! `msvc.h` and `file.h` are written by hand. `tests/types.rs` checks the layouts of all of them.
use super::*;
use std::sync::{LazyLock, OnceLock};

/// Windows types laid out for 4 or 8 byte pointers. Built once.
pub fn lib(ptr: u8) -> Arc<TypeLib> {
    static LIBS: [OnceLock<Arc<TypeLib>>; 2] = [const { OnceLock::new() }; 2];
    LIBS[(ptr == 8) as usize].get_or_init(|| Arc::new(build(if ptr == 8 { 8 } else { 4 }))).clone()
}
const SOURCE: &str = concat!(include_str!("base.h"), include_str!("flags.h"), include_str!("nt.h"), include_str!("msvc.h"), include_str!("file.h"), include_str!("sdk.h"), include_str!("km.h"));

fn build(ptr: u8) -> TypeLib {
    let mut lib = parse::c("Win32", SOURCE, ptr, &Types::default()).unwrap_or_else(|e| {
        debug_assert!(false, "{e}");
        TypeLib::new("Win32", ptr)
    });
    // An interface pointer leads to a table of functions.
    let tables: Vec<Arc<str>> = lib.defs.iter().filter(|d| d.name.ends_with("Vtbl") && matches!(d.kind, Kind::Struct(_))).map(|d| d.name.clone()).collect();
    for table in tables {
        let ty = Type::Pointer(Box::new(Type::Named(table.clone())));
        let kind = Kind::Struct(vec![Field { name: "lpVtbl".into(), ty, offset: 0, bits: None }]);
        lib.insert(Def { name: table[..table.len() - 4].into(), kind, size: ptr as u32, align: ptr as u32 });
    }
    // PDBs and older headers use the tags: `_PEB` is `PEB`.
    let mut also: Vec<(String, Type)> = lib.defs.iter().filter(|d| !matches!(d.kind, Kind::Alias(_)) && !d.name.contains("::") && !d.name.starts_with('_')).map(|d| (format!("_{}", d.name), Type::Named(d.name.clone()))).collect();
    // `STARTUPINFO` is the wide one, as with UNICODE defined.
    let wide = |n: &str| n.strip_suffix('W').filter(|n| !n.ends_with("RO")).map(|n| n.trim_end_matches('_').to_string());
    also.extend(lib.defs.iter().filter(|d| matches!(d.kind, Kind::Struct(_))).filter_map(|d| Some((wide(&d.name)?, Type::Named(d.name.clone())))));
    also.extend(parse::builtins(ptr).map(|(n, t)| (n.to_string(), t)));
    for (name, ty) in also {
        if lib.get(&name).is_none() {
            let (size, align) = match &ty {
                Type::Named(n) => lib.get(n).map_or((0, 1), |d| (d.size, d.align)),
                Type::Prim(Prim::Guid) => (16, 4),
                Type::Prim(p) => (p.size() as u32, p.size().max(1) as u32),
                _ => (ptr as u32, ptr as u32),
            };
            lib.insert(Def { name: name.into(), kind: Kind::Alias(ty), size, align });
        }
    }
    lib
}

type Codes = Vec<(u32, &'static str)>;

/// NTSTATUS, HRESULT and Win32 error codes, each sorted.
static CODES: LazyLock<[Codes; 3]> = LazyLock::new(|| {
    let mut out = [vec![], vec![], vec![]];
    let mut at = 0;
    for line in include_str!("codes.txt").lines() {
        match line.split_once(' ') {
            Some((v, name)) => out[at].extend(u32::from_str_radix(v, 16).ok().map(|v| (v, name))),
            None => at = ["[ntstatus]", "[hresult]", "[win32]"].iter().position(|h| *h == line).unwrap_or(0),
        }
    }
    out
});

fn code(table: usize, value: u32) -> Option<&'static str> {
    let t = &CODES[table];
    t.binary_search_by_key(&value, |c| c.0).ok().map(|i| t[i].1)
}

/// `STATUS_ACCESS_DENIED` for 0xC0000022. 0xC007xxxx carries a Win32 error.
pub fn ntstatus(value: u32) -> Option<&'static str> {
    code(0, value).or_else(|| if value >> 16 == 0xC007 { error(value & 0xFFFF) } else { None })
}

/// `E_ACCESSDENIED` for 0x80070005. HRESULTs also wrap Win32 errors and NTSTATUS values.
pub fn hresult(value: u32) -> Option<&'static str> {
    code(1, value).or_else(|| match value >> 16 {
        0x8007 => error(value & 0xFFFF),
        _ if value >> 28 == 0xD => code(0, value & !0x1000_0000),
        _ => None,
    })
}

/// `ERROR_ACCESS_DENIED` for 5.
pub fn error(value: u32) -> Option<&'static str> {
    code(2, value)
}

/// Numbers that are what they are because someone chose them to be recognised.
const MAGIC: &[(u8, u64, &str, &str)] = &[
    (2, 0x5A4D, "PE", "IMAGE_DOS_SIGNATURE (MZ)"),
    (2, 0x10B, "PE", "IMAGE_NT_OPTIONAL_HDR32_MAGIC"),
    (2, 0x20B, "PE", "IMAGE_NT_OPTIONAL_HDR64_MAGIC"),
    (2, 0x14C, "Machine", "IMAGE_FILE_MACHINE_I386"),
    (2, 0x8664, "Machine", "IMAGE_FILE_MACHINE_AMD64"),
    (2, 0xAA64, "Machine", "IMAGE_FILE_MACHINE_ARM64"),
    (2, 0x1C4, "Machine", "IMAGE_FILE_MACHINE_ARMNT"),
    (4, 0x0000_4550, "PE", "IMAGE_NT_SIGNATURE (PE)"),
    (4, 0x5344_5352, "Debug info", "CodeView PDB 7.0 (RSDS)"),
    (4, 0x3031_424E, "Debug info", "CodeView PDB 2.0 (NB10)"),
    (4, 0x6863_6952, "PE", "Rich header end"),
    (4, 0x504D_444D, "File", "MINIDUMP_SIGNATURE (MDMP)"),
    (4, 0x4547_4150, "File", "Kernel dump (PAGE)"),
    (4, 0x6667_6572, "File", "Registry hive (regf)"),
    (4, 0x424A_5342, "CLR", "Metadata signature (BSJB)"),
    (4, 0xFEEF_04BD, "Version", "VS_FFI_SIGNATURE"),
    (4, 0x1993_0520, "C++ exceptions", "EH_MAGIC_NUMBER1"),
    (4, 0x1993_0521, "C++ exceptions", "EH_MAGIC_NUMBER2"),
    (4, 0x1993_0522, "C++ exceptions", "EH_MAGIC_NUMBER3"),
    (4, 0xE06D_7363, "Exception", "C++ exception (msc)"),
    (4, 0xE043_4352, "Exception", ".NET exception (CCR)"),
    (4, 0x406D_1388, "Exception", "Set thread name"),
    (4, 0xBB40_E64E, "Security cookie", "Default __security_cookie"),
    (8, 0x2B99_2DDF_A232, "Security cookie", "Default __security_cookie"),
    (4, 0xCCCC_CCCC, "Fill", "Uninitialised stack memory (debug build)"),
    (4, 0xCDCD_CDCD, "Fill", "Uninitialised heap memory (debug CRT)"),
    (4, 0xDDDD_DDDD, "Fill", "Freed heap memory (debug CRT)"),
    (4, 0xFDFD_FDFD, "Fill", "Guard bytes around heap memory (debug CRT)"),
    (4, 0xFEEE_FEEE, "Fill", "Freed by HeapFree under a debugger"),
    (4, 0xBAAD_F00D, "Fill", "Uninitialised LocalAlloc memory under a debugger"),
    (4, 0xABAB_ABAB, "Fill", "Guard bytes after HeapAlloc memory"),
    (4, 0x6A09_E667, "Hash", "SHA-256 initial value 0"),
    (4, 0x428A_2F98, "Hash", "SHA-256 round constant 0"),
    (4, 0x6745_2301, "Hash", "MD5 and SHA-1 initial value 0"),
    (4, 0xEFCD_AB89, "Hash", "MD5 and SHA-1 initial value 1"),
    (4, 0xD76A_A478, "Hash", "MD5 round constant 0"),
    (4, 0xEDB8_8320, "Hash", "CRC-32 polynomial (reflected)"),
    (4, 0x811C_9DC5, "Hash", "FNV-1a 32-bit offset basis"),
    (8, 0xCBF2_9CE4_8422_2325, "Hash", "FNV-1a 64-bit offset basis"),
    (8, 0x100_0000_01B3, "Hash", "FNV-1a 64-bit prime"),
];

/// Well-known meanings of a number: `("NTSTATUS", "STATUS_ACCESS_DENIED")`. Best first, usually empty.
/// Codes that are small numbers are left out: a 5 is rarely ERROR_ACCESS_DENIED.
pub fn constants(value: u64, size: u8) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<_> = MAGIC.iter().filter(|m| m.1 == value && (m.0 == size || m.0 == 4 && size == 8)).map(|m| (m.2, m.3)).collect();
    // Error codes are 32 bits; a 64-bit register holds them extended either way.
    let code = match size {
        4 => value as u32,
        8 if value >> 32 == 0 && value as u32 >> 31 == 1 || value >> 31 == 0x1_FFFF_FFFF => value as u32,
        _ => return out,
    };
    // Single bits are flags.
    if !out.is_empty() || code.count_ones() < 2 {
        return out;
    }
    if code >> 30 != 0 {
        out.extend(ntstatus(code).map(|n| ("NTSTATUS", n)));
        if code >> 31 == 1 {
            out.extend(hresult(code).map(|n| ("HRESULT", n)));
        }
    } else if code >= 1000 && size == 4 {
        out.extend(error(code).map(|n| ("Win32 error", n)));
    }
    out
}

/// Well-known GUIDs: interface and class names.
pub fn guid(bytes: &[u8; 16]) -> Option<&'static str> {
    static GUIDS: LazyLock<Vec<([u8; 16], &'static str)>> = LazyLock::new(|| {
        let lines = include_str!("guids.txt").lines().filter_map(|l| l.split_once(' '));
        lines.filter_map(|(hex, name)| Some((u128::from_str_radix(hex, 16).ok()?.to_be_bytes(), name))).collect()
    });
    GUIDS.binary_search_by_key(bytes, |g| g.0).ok().map(|i| GUIDS[i].1)
}
