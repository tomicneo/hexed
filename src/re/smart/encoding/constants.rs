//! Algorithm constants under the cursor: single magic values, lookup tables from any
//! entry, and API names hashed the way shellcode does it.
use super::{Ctx, Suggestion, checksum::crc_table, insight};
use crate::re::smart::Insight;
use std::{collections::HashMap, sync::OnceLock};

const WORDS: &[(u32, &str)] = &[
    (0x67452301, "MD5 / SHA-1 initial state A"),
    (0xEFCDAB89, "MD5 / SHA-1 initial state B"),
    (0x98BADCFE, "MD5 / SHA-1 initial state C"),
    (0x10325476, "MD5 / SHA-1 initial state D"),
    (0xC3D2E1F0, "SHA-1 initial state E"),
    (0x5A827999, "SHA-1 round constant, rounds 0-19"),
    (0x6ED9EBA1, "SHA-1 round constant, rounds 20-39"),
    (0x8F1BBCDC, "SHA-1 round constant, rounds 40-59"),
    (0xCA62C1D6, "SHA-1 round constant, rounds 60-79"),
    (0xC1059ED8, "SHA-224 initial state"),
    (0x7380166F, "SM3 initial state"),
    (0x50A28BE6, "RIPEMD-160 round constant"),
    (0x9E3779B9, "Golden ratio: TEA family, hash mixing"),
    (0x61C88647, "Negated golden ratio: TEA family"),
    (0xC6EF3720, "TEA decryption sum (32 rounds)"),
    (0xE3779B90, "TEA decryption sum (16 rounds)"),
    (0xB7E15163, "RC5 / RC6 constant P32"),
    (0x61707865, "ChaCha / Salsa20 constant \"expa\""),
    (0x3320646E, "ChaCha / Salsa20 constant \"nd 3\""),
    (0x79622D32, "ChaCha / Salsa20 constant \"2-by\""),
    (0x6B206574, "ChaCha / Salsa20 constant \"te k\""),
    (0xEDB88320, "CRC-32 polynomial, reflected"),
    (0x04C11DB7, "CRC-32 polynomial"),
    (0x82F63B78, "CRC-32C polynomial, reflected"),
    (0x1EDC6F41, "CRC-32C polynomial"),
    (0x811C9DC5, "FNV-1 32-bit offset basis"),
    (0x01000193, "FNV-1 32-bit prime"),
    (0xCC9E2D51, "MurmurHash3 constant c1"),
    (0x1B873593, "MurmurHash3 constant c2"),
    (0x85EBCA6B, "MurmurHash3 finaliser"),
    (0xC2B2AE35, "MurmurHash3 finaliser"),
    (0x5BD1E995, "MurmurHash2 multiplier"),
    (0x9E3779B1, "xxHash32 prime 1"),
    (0x85EBCA77, "xxHash32 prime 2"),
    (0xC2B2AE3D, "xxHash32 prime 3"),
    (0x27D4EB2F, "xxHash32 prime 4"),
    (0x165667B1, "xxHash32 prime 5"),
    (0x9908B0DF, "Mersenne Twister matrix A"),
    (0x6C078965, "Mersenne Twister seeding multiplier"),
    (0x9D2C5680, "Mersenne Twister tempering mask B"),
    (0x41C64E6D, "LCG multiplier (ANSI C rand)"),
    (0x000343FD, "LCG multiplier (MSVC rand)"),
    (0x00269EC3, "LCG increment (MSVC rand)"),
    (0xBB40E64E, "Default /GS security cookie, 32-bit"),
    (0x3C6EF35F, "LCG increment (Numerical Recipes)"),
];

const QWORDS: &[(u64, &str)] = &[
    (0xCBF29CE484222325, "FNV-1 64-bit offset basis"),
    (0x00000100000001B3, "FNV-1 64-bit prime"),
    (0x9E3779B97F4A7C15, "64-bit golden ratio: SplitMix64, hash mixing"),
    (0xBF58476D1CE4E5B9, "SplitMix64 multiplier"),
    (0x94D049BB133111EB, "SplitMix64 multiplier"),
    (0x9E3779B185EBCA87, "xxHash64 prime 1"),
    (0xC2B2AE3D27D4EB4F, "xxHash64 prime 2"),
    (0x165667B19E3779F9, "xxHash64 prime 3"),
    (0x85EBCA77C2B2AE63, "xxHash64 prime 4"),
    (0x27D4EB2F165667C5, "xxHash64 prime 5"),
    (0xFF51AFD7ED558CCD, "MurmurHash3 64-bit finaliser"),
    (0xC4CEB9FE1A85EC53, "MurmurHash3 64-bit finaliser"),
    (0xC6A4A7935BD1E995, "MurmurHash2 64-bit multiplier"),
    (0x5851F42D4C957F2D, "PCG / Knuth LCG multiplier"),
    (0x736F6D6570736575, "SipHash initial state"),
    (0x646F72616E646F6D, "SipHash initial state"),
    (0x6C7967656E657261, "SipHash initial state"),
    (0x7465646279746573, "SipHash initial state"),
    (0x00002B992DDFA232, "Default /GS security cookie, 64-bit"),
    (0x6A09E667F3BCC908, "SHA-512 / BLAKE2b initial state"),
    (0xC96C5795D7870F42, "CRC-64/XZ polynomial, reflected"),
];

/// APIs that shellcode and loaders resolve by hash.
const APIS: &[(&str, &str)] = &[
    (
        "kernel32.dll",
        "LoadLibraryA LoadLibraryW LoadLibraryExA GetProcAddress GetModuleHandleA GetModuleHandleW VirtualAlloc VirtualAllocEx VirtualProtect \
         VirtualProtectEx VirtualFree VirtualQuery CreateProcessA CreateProcessW CreateThread CreateRemoteThread OpenProcess WriteProcessMemory \
         ReadProcessMemory ResumeThread GetThreadContext SetThreadContext QueueUserAPC WaitForSingleObject ExitProcess ExitThread TerminateProcess Sleep \
         WinExec CreateFileA CreateFileW ReadFile WriteFile CloseHandle GetFileSize CreateToolhelp32Snapshot Process32First Process32Next \
         IsDebuggerPresent CheckRemoteDebuggerPresent GetTickCount GetVersion CreateNamedPipeA ConnectNamedPipe HeapAlloc GetProcessHeap \
         SetUnhandledExceptionFilter FlushInstructionCache GetTempPathA CreateMutexA",
    ),
    (
        "ntdll.dll",
        "NtAllocateVirtualMemory NtProtectVirtualMemory NtWriteVirtualMemory NtCreateThreadEx NtMapViewOfSection NtUnmapViewOfSection \
         NtCreateSection NtOpenProcess NtQueueApcThread NtResumeThread NtQueryInformationProcess NtQuerySystemInformation NtSetInformationThread \
         NtClose NtDelayExecution RtlExitUserThread RtlMoveMemory LdrLoadDll LdrGetProcedureAddress RtlCreateHeap RtlDecompressBuffer",
    ),
    ("ws2_32.dll", "WSAStartup WSASocketA WSASocketW socket connect bind listen accept send recv closesocket gethostbyname"),
    ("wininet.dll", "InternetOpenA InternetConnectA HttpOpenRequestA HttpSendRequestA InternetReadFile InternetSetOptionA InternetOpenUrlA InternetErrorDlg"),
    ("winhttp.dll", "WinHttpOpen WinHttpConnect WinHttpOpenRequest WinHttpSendRequest WinHttpReceiveResponse WinHttpReadData WinHttpSetOption"),
    ("advapi32.dll", "RegOpenKeyExA RegSetValueExA OpenProcessToken AdjustTokenPrivileges CreateServiceA CryptDecrypt CryptAcquireContextA"),
    ("user32.dll", "MessageBoxA MessageBoxW FindWindowA GetAsyncKeyState SetWindowsHookExA"),
    ("urlmon.dll", "URLDownloadToFileA"),
    ("shell32.dll", "ShellExecuteA"),
];

fn ror13(h: u32, c: u8) -> u32 {
    h.rotate_right(13).wrapping_add(c as u32)
}

/// Metasploit's block_api hash: the UTF-16 upper-case module name plus the function name,
/// both with their terminators.
pub fn block_api(dll: &str, name: &str) -> u32 {
    let module = dll.bytes().chain([0]).flat_map(|c| [c.to_ascii_uppercase(), 0]).fold(0, ror13);
    name.bytes().chain([0]).fold(0, ror13).wrapping_add(module)
}

/// A table of 32-bit words found every `stride` bytes.
struct Table {
    name: &'static str,
    words: Vec<u32>,
    stride: usize,
}

struct Known {
    words: HashMap<u32, String>,
    qwords: HashMap<u64, &'static str>,
    tables: Vec<Table>,
    /// Word to `(table, index)`.
    index: HashMap<u32, (u8, u16)>,
    sbox: [u8; 256],
    inverse: [u8; 256],
}

fn sbox() -> [u8; 256] {
    let mut s = [0; 256];
    // Walk the field with a generator and its inverse.
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p ^= p << 1 ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        q ^= if q & 0x80 != 0 { 9 } else { 0 };
        s[p as usize] = (0..5).fold(0x63, |a, r| a ^ q.rotate_left(r));
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
}

fn primes() -> impl Iterator<Item = f64> {
    (2u32..).filter(|n| (2..*n).take_while(|d| d * d <= *n).all(|d| n % d != 0)).map(f64::from)
}

/// The first 32 fractional bits.
fn fraction(x: f64) -> u32 {
    (x.fract() * 4_294_967_296.0) as u32
}

fn known() -> &'static Known {
    static K: OnceLock<Known> = OnceLock::new();
    K.get_or_init(|| {
        let sbox = sbox();
        let mut inverse = [0; 256];
        sbox.iter().enumerate().for_each(|(i, &v)| inverse[v as usize] = i as u8);
        let double = |x: u8| x << 1 ^ if x & 0x80 != 0 { 0x1B } else { 0 };
        let te = |i: usize| {
            let (s, d) = (sbox[i], double(sbox[i]));
            u32::from_be_bytes([d, s, s, s ^ d])
        };
        let td = |i: usize| {
            let s = inverse[i];
            let (a, b, c) = (double(s), double(double(s)), double(double(double(s))));
            u32::from_be_bytes([a ^ b ^ c, c ^ s, c ^ b ^ s, c ^ a ^ s])
        };
        let msb = |i: usize| (0..8).fold((i as u32) << 24, |c, _| c << 1 ^ if c >> 31 == 1 { 0x04C1_1DB7 } else { 0 });
        let crc64 = |i: usize| ((0..8).fold(i as u64, |c, _| c >> 1 ^ if c & 1 == 1 { 0xC96C_5795_D787_0F42 } else { 0 }) >> 32) as u32;
        let table = |name, stride, words: Vec<u32>| Table { name, words, stride };
        let all = |f: &dyn Fn(usize) -> u32| (0..256).map(f).collect::<Vec<u32>>();
        let mut tables = vec![
            table("CRC-32 table", 4, crc_table(0xEDB8_8320).to_vec()),
            table("CRC-32C table", 4, crc_table(0x82F6_3B78).to_vec()),
            table("CRC-32 table, most significant bit first", 4, all(&msb)),
            table("CRC-64/XZ table", 8, all(&crc64)),
            table("SHA-256 round constants", 4, primes().take(64).map(|p| fraction(p.cbrt())).collect()),
            table("SHA-256 initial state", 4, primes().take(8).map(|p| fraction(p.sqrt())).collect()),
            table("SHA-512 round constants", 8, primes().take(80).map(|p| fraction(p.cbrt())).collect()),
            table("SHA-512 initial state", 8, primes().take(8).map(|p| fraction(p.sqrt())).collect()),
            table("SHA-384 initial state", 8, primes().skip(8).take(8).map(|p| fraction(p.sqrt())).collect()),
            table("MD5 round constants", 4, (1..=64).map(|i| ((i as f64).sin().abs() * 4_294_967_296.0) as u32).collect()),
            table(
                "Blowfish P-array",
                4,
                vec![
                    0x243F6A88, 0x85A308D3, 0x13198A2E, 0x03707344, 0xA4093822, 0x299F31D0, 0x082EFA98, 0xEC4E6C89, 0x452821E6, 0x38D01377, 0xBE5466CF,
                    0x34E90C6C, 0xC0AC29B7, 0xC97C50DD, 0x3F84D5B5, 0xB5470917, 0x9216D5D9, 0x8979FB1B,
                ],
            ),
        ];
        const TE: [&str; 4] = ["AES encryption table Te0", "AES encryption table Te1", "AES encryption table Te2", "AES encryption table Te3"];
        const TD: [&str; 4] = ["AES decryption table Td0", "AES decryption table Td1", "AES decryption table Td2", "AES decryption table Td3"];
        for r in 0..4 {
            tables.push(table(TE[r], 4, all(&|i| te(i).rotate_right(r as u32 * 8))));
            tables.push(table(TD[r], 4, all(&|i| td(i).rotate_right(r as u32 * 8))));
        }
        let mut index = HashMap::new();
        for (t, table) in tables.iter().enumerate() {
            for (i, &w) in table.words.iter().enumerate().filter(|w| *w.1 != 0) {
                index.entry(w).or_insert((t as u8, i as u16));
            }
        }
        let mut words: HashMap<u32, String> = HashMap::new();
        for (dll, names) in APIS {
            for n in names.split_whitespace() {
                let api = format!("{}!{n}", dll.trim_end_matches(".dll"));
                let fnv = n.bytes().fold(0x811C_9DC5u32, |h, c| (h ^ c as u32).wrapping_mul(0x0100_0193));
                let djb = n.bytes().fold(5381u32, |h, c| h.wrapping_mul(33).wrapping_add(c as u32));
                for (kind, h) in [
                    ("ROR-13 with module, as Metasploit", block_api(dll, n)),
                    ("ROR-13", n.bytes().fold(0, ror13)),
                    ("ROR-13 with terminator", n.bytes().chain([0]).fold(0, ror13)),
                    ("CRC-32", crc32fast::hash(n.as_bytes())),
                    ("FNV-1a", fnv),
                    ("djb2", djb),
                ] {
                    // The odd small hash would match ordinary numbers.
                    if h < 1 << 24 {
                        continue;
                    }
                    words.entry(h).or_insert(format!("Hash of {api}\n{kind} of the API name"));
                }
            }
        }
        words.extend(WORDS.iter().map(|w| (w.0, w.1.to_string())));
        Known { words, qwords: QWORDS.iter().copied().collect(), tables, index, sbox, inverse }
    })
}

pub fn warm() {
    known();
}

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    let (b, at, base) = ctx.window(2100, 2100);
    if let Some(i) = table(ctx, &b, at, base).or_else(|| byte_table(ctx, &b, at, base)).or_else(|| scalar(ctx, &b, at, base)) {
        out.push(i);
    }
}

fn word(b: &[u8], at: usize) -> Option<[u8; 4]> {
    b.get(at..at.checked_add(4)?)?.try_into().ok()
}

fn found_table(ctx: &Ctx, name: &str, entry: usize, count: usize, order: &str, start: u64, end: u64) -> Insight {
    let detail = format!("Entry {entry:X} of {count:X}, all entries match{order}");
    let action = (ctx.focus != (start..end)).then_some(("Select table", Suggestion::Select(start..end)));
    insight("crypto-table", name.to_string(), detail, start..end, 0.99, action)
}

fn table(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    let k = known();
    // Words may start up to three bytes back, and may be the far half of a 64-bit entry.
    let from = if ctx.selected { at } else { at.saturating_sub(7) };
    for p in from..=at + 4 {
        let Some(w) = word(b, p) else { break };
        for (big, v) in [(false, u32::from_le_bytes(w)), (true, u32::from_be_bytes(w))] {
            let Some(&(t, i)) = k.index.get(&v) else { continue };
            let t = &k.tables[t as usize];
            // The upper half of a little-endian 64-bit entry comes second.
            let half = if t.stride == 8 && !big { 4 } else { 0 };
            let Some(start) = p.checked_sub(i as usize * t.stride + half) else { continue };
            let end = start + t.words.len() * t.stride;
            let all = (start..end).contains(&at)
                && t.words.iter().enumerate().all(|(i, &x)| word(b, start + i * t.stride + half) == Some(if big { x.to_be_bytes() } else { x.to_le_bytes() }));
            if all {
                let order = if big { " (big-endian)" } else { "" };
                return Some(found_table(ctx, t.name, (at - start) / t.stride, t.words.len(), order, base + start as u64, base + end as u64));
            }
        }
    }
    None
}

fn byte_table(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    let k = known();
    // An S-box holds each value once, so the byte itself tells where the table starts.
    [("AES S-box", &k.sbox, &k.inverse), ("AES inverse S-box", &k.inverse, &k.sbox)].into_iter().find_map(|(name, t, inverse)| {
        let i = inverse[b[at] as usize] as usize;
        let start = at.checked_sub(i)?;
        (b.get(start..start + 256)? == t).then(|| found_table(ctx, name, i, 256, "", base + start as u64, base + start as u64 + 256))
    })
}

fn scalar(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    let k = known();
    // In code the cursor rests on the instruction, a few bytes ahead of its immediate.
    let last = if ctx.exec { at + 7 } else { at };
    let report = |p: usize, n: usize, value: String, name: &str| {
        let r = base + p as u64..base + (p + n) as u64;
        let (title, kind) = name.split_once('\n').unwrap_or((name, "Well-known constant"));
        let id = if kind.starts_with("Well") { "crypto-constant" } else { "api-hash" };
        let action = Some(("Copy value", Suggestion::Copy(value.clone())));
        Some(insight(id, title.to_string(), format!("{kind}, {value}"), r, 0.95, action))
    };
    let from = |n: usize| if ctx.selected { at } else { at.saturating_sub(n) };
    for p in from(7)..=last {
        let Some(w) = b.get(p..p + 8).and_then(|w| <[u8; 8]>::try_from(w).ok()) else { break };
        for v in [u64::from_le_bytes(w), u64::from_be_bytes(w)] {
            if let Some(name) = k.qwords.get(&v) {
                return report(p, 8, format!("0x{v:016X}"), name);
            }
        }
    }
    for p in from(3)..=last {
        let Some(w) = word(b, p) else { break };
        for v in [u32::from_le_bytes(w), u32::from_be_bytes(w)] {
            if let Some(name) = k.words.get(&v) {
                return report(p, 4, format!("0x{v:08X}"), name);
            }
        }
    }
    None
}
