//! The language of conditions, logs, kept values and the palette.
use hexed::core::ask::{Ask, Func, Mistake, Named, Scope, Template, Value};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// A stopped thread. Like a `Moment` it knows whole registers, but not their parts.
struct Fake {
    bits: u32,
    registers: Vec<(&'static str, u128, u8)>,
    /// From 1000 on.
    memory: Vec<u8>,
    names: Vec<(&'static str, Value)>,
    before: Option<Box<Fake>>,
    asked: Cell<usize>,
}

const NUMBER: fn(u128) -> Value = |v| Value::Number { v, bytes: 8 };

impl Fake {
    fn new(bits: u32) -> Self {
        let size = (bits / 8) as u8;
        let wide = [("rax", 0xFFFF_FFFF), ("rcx", 0x1234), ("rsp", 0x1000), ("rflags", 0x246), ("rip", 0)];
        let narrow = [("eax", 0xFFFF_FFFF), ("ecx", 0x1234), ("esp", 0x1000), ("eflags", 0x246), ("eip", 0)];
        let mut registers: Vec<_> = if bits == 64 { wide } else { narrow }.into_iter().map(|(n, v)| (n, v, size)).collect();
        for n in ["rdx", "rbx", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"].iter().filter(|_| bits == 64) {
            registers.push((n, 0, 8));
        }
        registers.extend([("zf", 1, 0), ("cf", 0, 0), ("cs", 0, 2), ("xmm1", 0xFF << 100, 16)]);
        // Memory from 1000 to 1100 holds its own low address byte.
        Self { bits, registers, memory: (0..=255).collect(), names: vec![("hits", NUMBER(10))], before: None, asked: Cell::new(0) }
    }

    fn set(&mut self, name: &str, v: u128) {
        self.registers.iter_mut().find(|r| r.0 == name).unwrap().1 = v;
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        self.memory[at - 0x1000..][..bytes.len()].copy_from_slice(bytes);
    }

    fn ask(&self, text: &str) -> Result<Value, String> {
        Ask::parse(text, self.bits).map_err(|e| e.text)?.value(self)
    }

    fn holds(&self, text: &str) -> Result<bool, String> {
        Ask::parse(text, self.bits).map_err(|e| e.text)?.holds(self)
    }

    fn number(&self, text: &str) -> u128 {
        match self.ask(text) {
            Ok(Value::Number { v, .. }) => v,
            other => panic!("{text}: {other:?}"),
        }
    }
}

impl Scope for Fake {
    fn name(&self, name: &str) -> Option<Value> {
        self.asked.set(self.asked.get() + 1);
        let r = self.registers.iter().find(|r| r.0 == name).map(|r| Value::Number { v: r.1, bytes: r.2 });
        r.or_else(|| self.names.iter().find(|n| n.0 == name).map(|n| n.1.clone()))
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let there = va.checked_sub(0x1000).and_then(|at| self.memory.get(at as usize..)).unwrap_or_default();
        let n = there.len().min(out.len());
        out[..n].copy_from_slice(&there[..n]);
        n
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        match (what, x) {
            (Func::Module, Value::Number { v: 0x40_0000..0x41_0000, .. }) => Some(Value::Text("Game.exe".into())),
            (Func::Module, _) => Some(Value::Nothing),
            _ => None,
        }
    }
    fn before(&self) -> Option<&dyn Scope> {
        self.before.as_deref().map(|b| b as &dyn Scope)
    }
}

/// Names as `session::lower` finds them.
fn names(name: &str) -> Option<Named> {
    Some(match name {
        "add" => Named::Number(0x40_1000),
        "cf" => Named::Number(0x40_1100),
        "error" => Named::Number(0x40_1200),
        "Player::hit" | "game.exe!Player::hit" => Named::In { module: "game.exe".into(), rva: 0x2000 },
        "std::vector<int>::size" => Named::Number(0x40_1300),
        "game" => Named::In { module: "game.exe".into(), rva: 0 },
        "Player.health" => Named::Field { offset: 8, size: 4 },
        "Player.name" => Named::Field { offset: 0x10, size: 32 },
        "Player.next" => Named::Field { offset: 0, size: 8 },
        "health" => Named::Is(Ask::parse("[rsp+8]", 64).unwrap()),
        "twice" => Named::Is(Ask::parse("health * 2", 64).unwrap()),
        "key" => Named::Is(Ask::parse("text(rsp+20)", 64).unwrap()),
        "pw" => Named::Is(Ask::parse("\"add\"", 64).unwrap()),
        "again" => Named::Is(Ask::parse("pw", 64).unwrap()),
        "round" => Named::Is(Ask::parse("trip + 1", 64).unwrap()),
        "trip" => Named::Is(Ask::parse("round + 1", 64).unwrap()),
        _ => return None,
    })
}

fn lowered(text: &str) -> Result<Ask, Mistake> {
    Ask::parse(text, 64)?.lower(&names)
}

// ---- as before

#[test]
fn old_conditions_mean_the_same() {
    let (wide, narrow) = (Fake::new(64), Fake::new(32));
    for text in [
        "rcx == 1234", "ecx == 0x1234", "cx==1234h", "cl == 34 && ch == 12", "RCX == 0n4660", "rcx == #4660", "hits == 0n10", "hits % 5 == 0", "zf", "!cf",
        "[rsp+8] == 0f0e0d0c0b0a0908", "dword [rsp+4] == 07060504", "byte ptr [rsp + rcx - 1230] == 4", "word[1002] == 0302", "eax == -1", "ecx == 1234 || [0] == 1",
        "(rcx & f) == 4", "rcx & f == 4", "2 + 3 * 4 == e", "10 - 4 - 4 == 8", "1 << 4 == 10", "~cl == cb", "!(rcx < 5)", "0ah == 0n10", "r8 == 0 && r8d == 0 && r8b == 0",
        "rip == 0", "[([rsp] & 0) + 1000] != 0", "-1 == rax - rax - 1", "al >= ff", "cs == 0", "1 << 40 == 0", "ffffffffffffffff + 2 == 1", "0 - 1 >> 3f == 1", "r08 == 0",
    ] {
        assert_eq!(wide.holds(text), Ok(true), "{text}");
    }
    for text in ["eax == -1", "[esp+4] == 07060504", "qword [esp] == 0706050403020100", "[esp - 4 + 4] == 03020100", "eip == 0", "[100001000] == 03020100"] {
        assert_eq!(narrow.holds(text), Ok(true), "{text}");
    }
    for text in ["rcx == 5", "rcx == 4660", "[0] == 1 && 1", "0"] {
        assert_ne!(wide.holds(text), Ok(true), "{text}");
    }
    assert_eq!(wide.holds("0 && [0]"), Ok(false));
    assert_eq!(wide.holds("1 || [0]"), Ok(true));
}

#[test]
fn mistakes_say_what_and_where() {
    for (text, at, part) in [
        ("rcx = 5", 4..5, "=="), ("rcx == ", 7..7, "missing"), ("(rcx", 4..4, ")"), ("[rcx", 4..4, "]"), ("  dword rcx", 2..7, "[address]"), ("rcx == 5 5", 9..10, "'5'"),
        ("rcx == ,", 7..8, "','"), ("", 0..0, "nothing"), ("   ", 3..3, "nothing"), ("text rcx", 0..4, "( )"), ("text(rcx", 8..8, ")"), ("rcx: + 1", 5..5, "field"),
        ("rcx == \"ab", 7..10, "\""), ("é = 1", 3..4, "=="), ("1 € 2", 2..5, "'€'"),
        // What needs quotes says so.
        ("text(rcx) == 'secret'", 13..14, "double quotes"), ("text(rcx) == “secret”", 13..16, "double quotes"), ("std::vector<int>::size", 16..17, "in quotes"), ("operator new", 9..12, "in quotes"),
        ("text(rcx) == add", 13..16, "in quotes"), ("said ~ error ", 7..12, "in quotes"), ("rcx + 1 ~ \"a\"", 0..7, "text( )"), ("5 == module(rip)", 0..1, "in quotes"),
        // And segments are not fields.
        ("gs:[0x30] == 1", 0..2, "gs:"), ("dword ptr ds:[rcx]", 10..12, "Leave out ds:"), ("[SS : rcx]", 1..3, "Leave out ss:"),
    ] {
        let e = Ask::parse(text, 64).unwrap_err();
        assert_eq!(e.at, at, "{text}: {e}");
        assert!(e.text.contains(part), "{text}: {e}");
    }
    let e = Ask::parse("1 + rax", 32).unwrap_err();
    assert_eq!((e.at, e.text.contains("32-bit")), (4..7, true));
    for (text, at, part) in [
        ("rcx == nope", 7..11, "in quotes"), ("rcx == \"nope\" ", 7..13, "text( )"), ("rcx == 0n12a", 7..12, "0n10"), ("@", 0..1, "'@'"), ("é", 0..2, "é"), ("rcx:Player.nope + 1", 4..15, "Player.nope"),
        ("rcx:add", 4..7, "not a field"), ("1 + Player.health", 4..17, "before it"), ("1 + round", 4..9, "back to itself"), ("nope.exe!main", 0..13, "nope.exe!main"),
        ("api-ms-win-crt.dll!open", 0..3, "in quotes"), ("text(rcx) == secret", 13..19, "in quotes"), ("secret ~ said", 0..6, "in quotes"), ("module(rip) == game.exe", 15..23, "in quotes"),
        ("health == text(rcx)", 0..6, "in quotes"), ("twice ~ \"a\"", 0..5, "text( )"),
    ] {
        let e = lowered(text).unwrap_err();
        assert_eq!(e.at, at, "{text}: {e}");
        assert!(e.text.contains(part), "{text}: {e}");
    }
    // What only shows while it is asked.
    let s = Fake::new(64);
    for (text, part) in [("1 / 0", "zero"), ("[1]", "cannot be read"), ("nope", "nope"), ("result", "result"), ("text(rsp) + 1", "calculated"), ("said ~ rcx", "text( )"), ("said ~ \"a\"", "said"), ("5 ~ \"a\"", "text( )"), ("arg(0)", "from 1")] {
        let e = s.ask(text).unwrap_err();
        assert!(e.contains(part), "{text}: {e}");
    }
}

// ---- words

#[test]
fn every_register_name() {
    let of = |bits: u32| {
        let mut s = Fake::new(bits);
        s.registers.clear();
        let whole: &[&'static str] = if bits == 64 {
            &["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "rip", "rflags"]
        } else {
            &["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "eip", "eflags"]
        };
        for (i, r) in whole.iter().enumerate() {
            let v = 0x8182_8384_8586_8788u64 + 0x0101_0101 * i as u64;
            s.registers.push((r, if bits == 64 { v } else { v as u32 as u64 }.into(), (bits / 8) as u8));
        }
        for (i, r) in ["cf", "pf", "af", "zf", "sf", "tf", "if", "df", "of"].into_iter().enumerate() {
            s.registers.push((r, (i & 1) as u128, 0));
        }
        for r in ["cs", "ds", "es", "fs", "gs", "ss", "mxcsr", "fctrl", "fstat", "ftag", "st0", "st7", "xmm0", "xmm7", "ymm0h", "ymm7h", "dr0", "dr1", "dr2", "dr3", "dr6", "dr7"] {
            s.registers.push((r, 0x51, 2));
        }
        s
    };
    let (wide, narrow) = (of(64), of(32));
    for s in [&wide, &narrow] {
        for (r, v, _) in &s.registers {
            assert_eq!(s.number(r), *v, "{r}");
            assert_eq!(s.number(&r.to_uppercase()), *v, "{r}");
            // In quotes it is somebody's name, never the register.
            assert!(s.ask(&format!("\"{r}\"")).unwrap_err().contains("nothing called"), "{r}");
            // And a number that looks like one keeps its value when it is written.
            let ask = Ask::parse(r, s.bits).unwrap();
            assert_eq!(ask.text(), *r);
        }
        let e = if s.bits == 64 { 'r' } else { 'e' };
        for (i, r) in ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"].into_iter().enumerate() {
            let v = s.number(&format!("{e}{r}"));
            assert_eq!((s.number(&format!("e{r}")), s.number(r)), (v & 0xFFFF_FFFF, v & 0xFFFF), "{r}");
            if i < 4 {
                let l = &r[..1];
                assert_eq!((s.number(&format!("{l}l")), s.number(&format!("{l}h"))), (v & 0xFF, v >> 8 & 0xFF), "{r}");
            } else if s.bits == 64 {
                assert_eq!(s.number(&format!("{r}l")), v & 0xFF);
            }
        }
        assert_eq!(s.number("eflags"), s.registers.iter().find(|r| r.0.ends_with("flags")).unwrap().1 & 0xFFFF_FFFF);
    }
    assert_eq!(wide.number("eip"), wide.number("rip") & 0xFFFF_FFFF);
    for i in 8..16 {
        let v = wide.number(&format!("r{i}"));
        assert_eq!([("d", 32), ("w", 16), ("b", 8)].map(|(e, bits)| wide.number(&format!("r{i}{e}")) == v & ((1 << bits) - 1)), [true; 3]);
    }
    for r in ["rax", "rip", "rflags", "r8", "r15d", "spl", "xmm8", "ymm15h"] {
        assert!(Ask::parse(r, 64).is_ok());
        assert!(Ask::parse(r, 32).unwrap_err().text.contains("32-bit"), "{r}");
    }
    for r in ["r16", "xmm16", "st8", "r7d", "ymm3"] {
        assert!(lowered(r).unwrap_err().text.contains("nothing called"), "{r}");
    }
}

#[test]
fn a_word_is_a_register_then_reserved_then_a_number_then_a_name() {
    let mut s = Fake::new(64);
    s.names.extend([("game.exe", NUMBER(0x40_0000)), ("error", NUMBER(2))]);
    let v = |text: &str| match lowered(text).unwrap().value(&s) {
        Ok(Value::Number { v, .. }) => v,
        other => panic!("{text}: {other:?}"),
    };
    assert_eq!([v("cf"), v("\"cf\""), v("0cf")], [0, 0x40_1100, 0xCF]);
    assert_eq!([v("error"), v("ERROR"), v("\"error\"")], [2, 2, 0x40_1200]);
    assert_eq!([v("add"), v("ADD"), v("\"add\"")], [0xADD, 0xADD, 0x40_1000]);
    assert_eq!([v("Player::hit"), v("game.exe!Player::hit + 4"), v("\"std::vector<int>::size\"")], [0x40_2000, 0x40_2004, 0x40_1300]);
    assert_eq!([v("game + 12"), v("game.exe+12340")], [0x40_0012, 0x41_2340]);
    assert_eq!(v("rcx!=1234"), 0);
    // A module that is not there yet is left to whoever knows when it comes.
    assert_eq!(lowered("[user32.dll+10]").unwrap().text(), "[user32.dll+10]");
    assert_eq!(lowered("Player::hit").unwrap().text(), "game.exe+2000");
    for name in ["Player::~Player", "?hit@Player@@QEAAXXZ", "operator_new", "game.exe!sub_140001000", ".text", "$LN5", "größe", "7zip.exe"] {
        assert_eq!(Ask::parse(name, 64).unwrap().text(), name);
    }
    assert_eq!(Ask::parse(r#""a \"b\" \\ c\d""#, 64).unwrap().text(), r#""a \"b\" \\ c\\d""#);
}

#[test]
fn reserved_words_and_what_has_no_answer() {
    let mut s = Fake::new(64);
    s.names.extend([("error", NUMBER(5)), ("thread", NUMBER(0x1A4)), ("result", Value::Nothing), ("said", Value::Text("Loading Level 3".into()))]);
    for text in [
        "error == 5 && thread == 1a4", "said ~ \"level\"", "said == \"Loading Level 3\"", "said != \"loading level 3\"", "\"loading level 3!\" ~ said", "!(said ~ \"level 4\")", "said ~ \"\"",
        "result != 5", "!result", "!(result == 5) && !(result < 5) && !(result >= 5)", "result == result", "!(result + 1)", "!([result])", "!(text(result) ~ \"a\")", "said",
        "said > \"L\" && \"L\" < said",
    ] {
        assert_eq!(s.holds(text), Ok(true), "{text}");
    }
    assert_eq!(s.ask("result * 2"), Ok(Value::Nothing));
    assert_eq!(s.ask("-1"), Ok(NUMBER(u64::MAX.into())));
    assert_eq!(s.ask("zf"), Ok(Value::Number { v: 1, bytes: 1 }));
}

#[test]
fn wide_numbers() {
    let s = Fake::new(64);
    for text in ["xmm1 == ff0000000000000000000000000", "xmm1 >> 60 == ff0", "xmm1 >> 0n100 == ff", "~xmm1 & 1", "xmm1 != -1", "xmm1 | ~xmm1 == -1", "xmm1 * 0 == 0"] {
        assert_eq!(s.holds(text), Ok(true), "{text}");
    }
    assert!(lowered("1ffffffffffffffffffffffffffffffff").is_err(), "more than 128 bits");
}

// ---- functions

#[test]
fn arguments_are_where_windows_puts_them() {
    let mut s = Fake::new(64);
    (s.set("rdx", 2), s.set("r8", 3), s.set("r9", 4));
    s.put(0x1028, &5u64.to_le_bytes());
    s.put(0x1050, &10u64.to_le_bytes());
    assert_eq!([1, 2, 3, 4, 5].map(|n| s.number(&format!("arg({n})"))), [0x1234, 2, 3, 4, 5]);
    assert_eq!(s.number("arg(0n10)"), 10);
    let mut s = Fake::new(32);
    s.put(0x1004, &[1, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!([s.number("arg(1)"), s.number("arg(2)")], [1, 2]);
    assert!(s.ask("arg(80)").unwrap_err().contains("cannot be read"));
    assert!(s.ask("arg(-1)").is_err());
}

#[test]
fn texts_in_both_encodings() {
    let mut s = Fake::new(64);
    let wide = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let cases: Vec<(Vec<u8>, Value)> = [
        (b"secret\0\x01".to_vec(), "secret"), (wide("secret"), "secret"), (b"a\0zz\0".to_vec(), "a"), (wide("a"), "a"), (wide("ab"), "ab"), (b"\0".to_vec(), ""), ("größe\0".as_bytes().to_vec(), "größe"),
        (wide("Größe"), "Größe"), (wide("Привет"), "Привет"), (wide("中文字"), "中文字"), (wide("Übung"), "Übung"), (b"two\r\n\tlines\0".to_vec(), "two\r\n\tlines"),
        (wide("smile 😀"), "smile 😀"),
    ]
    .into_iter()
    .map(|(b, t)| (b, Value::Text(t.into())))
    .chain([(vec![1, 2, 3, 0], Value::Nothing), (vec![0xFF, 0xFF, 0xFF, 0xFF, 0, 0], Value::Nothing)])
    .collect();
    for (bytes, text) in cases {
        s.memory.fill(0xCC);
        s.put(0x1000, &bytes);
        assert_eq!(s.ask("text(rsp)"), Ok(text), "{bytes:X?}");
    }
    // Windows-1252, which nearly always could be UTF-16 as well, whatever stands behind it.
    for text in [
        "für", "Tür", "Füße", "Müller", "Größe", "é", "à", "ß", "café", "été", "naïve", "Schlüssel ungültig", "Über", "é1", "año", "Señor", "façade", "Zürich", "Öl", "MÄRZ", "Überprüfung", "déjà vu",
        "Datei nicht gefunden: Prüfen Sie den Schlüssel", "C:\\Müller\\Öl.txt",
    ] {
        for behind in [&[0; 32][..], &[0xCC; 32], b"next string\0more\0"] {
            s.memory = text.chars().map(|c| c as u8).chain([0]).chain(behind.iter().copied()).collect();
            assert_eq!(s.ask("text(rsp)"), Ok(Value::Text(text.into())), "{behind:X?}");
        }
    }
    s.memory = b"20 \x80 \x96 \x84gut\x93\0".to_vec();
    assert_eq!(s.holds("text(rsp) == \"20 € – „gut“\""), Ok(true));
    // And what is UTF-16 stays that, whatever its bytes look like in the older one.
    for text in ["文件", "错误", "保存", "日本語", "ファイル名", "エラー", "확인", "한글", "취소", "Datei 文件", "Žluťoučký", "שלום"] {
        s.memory = wide(text);
        assert_eq!(s.ask("text(rsp)"), Ok(Value::Text(text.into())));
    }
    assert_eq!(s.ask("text(0)"), Ok(Value::Nothing));
    // One that does not end is cut, also in the middle of a letter.
    for (letters, whole) in [("é", 512), ("x", 1024), ("aé", 1023)] {
        s.memory = letters.as_bytes().repeat(2000);
        let Ok(Value::Text(t)) = s.ask("text(rsp)") else { panic!("{letters}") };
        assert!(t.len() <= 1024 && t.chars().count() >= whole.min(680), "{letters}: {}", t.chars().count());
    }
    s.memory = wide(&"😀".repeat(1000))[2..].to_vec();
    assert!(s.ask("text(rsp)").is_ok());
    s.memory = wide(&format!("xyz{}", "😀".repeat(1000)));
    assert!(matches!(s.ask("text(rsp)"), Ok(Value::Text(t)) if t.chars().count() == 257));

    s.memory = b"secret\0".to_vec();
    for text in ["text(rsp) == \"secret\"", "\"secret\" == text(rsp)", "text(rsp) != \"Secret\"", "text(rsp) ~ \"CRE\"", "text(rsp + 3) == \"ret\"", "text(0) != \"secret\"", "!(text(0) == \"secret\")", "text(arg(1)) != \"x\""] {
        assert_eq!(s.holds(text), Ok(true), "{text}");
    }
}

#[test]
fn a_text_in_quotes_can_be_a_name_elsewhere() {
    let mut s = Fake::new(64);
    s.put(0x1020, b"add\0");
    // `add` is also a function. Beside a text the text is meant, beside a number the function.
    for text in ["text(rsp+20) == \"add\"", "\"add\" == key", "key ~ \"add\"", "\"add\" == 401000", "401000 == \"add\"", "module(\"add\") == \"game.exe\"", "module(rcx) != \"game.exe\""] {
        assert_eq!(lowered(text).unwrap().holds(&s), Ok(true), "{text}");
    }
    // A kept text is one too.
    for text in ["key == pw", "pw == key", "key ~ pw", "text(rsp+20) == again"] {
        assert_eq!(lowered(text).unwrap().holds(&s), Ok(true), "{text}");
    }
    assert!(lowered("key == \"no such name\"").is_ok());
    assert!(lowered("rcx == \"no such name\"").is_err());
}

#[test]
fn fields_through_a_pointer() {
    let s = Fake::new(64);
    let ask = |text: &str| lowered(text).unwrap();
    assert_eq!(ask("rsp:Player.health").value(&s), Ok(Value::Number { v: 0x0B0A_0908, bytes: 4 }));
    assert_eq!(ask("rsp:Player.health * 2 + 1").text(), "dword [rsp+8]*2+1");
    // An array is where it lies.
    assert_eq!(ask("text(rsp:Player.name)").text(), "text(rsp+10)");
    assert_eq!(ask("rsp:Player.next:Player.health").text(), "dword [[rsp]+8]");
    assert_eq!(ask("-[rsp]:Player.health").text(), "-dword [[rsp]+8]");
    assert_eq!(Ask::parse("(rcx + 8):Player.health", 64).unwrap().text(), "(rcx+8):Player.health");
    assert!(s.ask("rsp:Player.health").unwrap_err().contains("Player.health"));
}

#[test]
fn changed_asks_the_stop_before() {
    let mut s = Fake::new(64);
    assert_eq!(s.ask("changed(rcx)"), Ok(Value::Nothing), "there was none");
    let mut before = Fake::new(64);
    before.set("rcx", 0x1230);
    before.put(0x1020, b"old\0");
    before.memory.truncate(0x80);
    s.put(0x1020, b"new\0");
    s.names.push(("error", NUMBER(1)));
    // It has one before it, which nobody asks.
    before.before = Some(Box::new(Fake::new(64)));
    s.before = Some(Box::new(before));
    for text in ["changed(rcx)", "changed(cl)", "changed(rcx) && rcx == 1234", "changed(text(rsp+20))", "changed(byte [rsp+20])", "!changed(rax)", "!changed([rsp])"] {
        assert_eq!(s.holds(text), Ok(true), "{text}");
    }
    for text in ["changed([rsp+90])", "changed(error)", "changed(changed(rcx))"] {
        assert_eq!(s.ask(text), Ok(Value::Nothing), "{text}");
    }
    assert!(s.ask("changed([0])").is_err(), "it cannot be read now");
}

// ---- names

#[test]
fn kept_names_are_replaced_in_turn() {
    let s = Fake::new(64);
    assert_eq!(lowered("twice + 1").unwrap().text(), "[rsp+8]*2+1");
    assert_eq!(lowered("2 * twice").unwrap().text(), "2*([rsp+8]*2)");
    assert_eq!(lowered("twice").unwrap().value(&s), s.ask("[rsp+8] * 2"));
    // n8 leads through eight others, n9 through nine.
    let chain = |n: &str| match n.strip_prefix("next")?.parse().ok()? {
        0 => Some(Named::Number(7)),
        i => Some(Named::Is(Ask::parse(&format!("next{}", i - 1), 64).unwrap())),
    };
    let lower = |text: &str| Ask::parse(text, 64).unwrap().lower(&chain);
    assert_eq!(lower("next8").unwrap().text(), "7");
    let e = lower("1 + next9").unwrap_err();
    assert_eq!(e.at, 4..9);
    assert!(e.text.contains("8 other names"), "{e}");
}

#[test]
fn names_cannot_grow_without_end() {
    // Each stands for the one before a hundred times over.
    let many = |n: &str| {
        let i: u32 = n.strip_prefix("next")?.parse().ok()?;
        let one = if i == 0 { "1".into() } else { format!("next{}", i - 1) };
        Some(Named::Is(Ask::parse(&vec![one; 100].join("+"), 64).unwrap()))
    };
    let start = Instant::now();
    assert!(Ask::parse("next0", 64).unwrap().lower(&many).is_ok());
    let e = Ask::parse("next6", 64).unwrap().lower(&many).unwrap_err();
    assert!(e.text.contains("too long"), "{e}");
    assert!(start.elapsed() < Duration::from_secs(2));
}

// ---- whatever is typed

/// xorshift64*, so that a run can be repeated.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize % n
    }
    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
    fn question(&mut self, deep: usize) -> String {
        let atoms = ["rax", "cl", "ah", "zf", "xmm1", "5", "0n12", "ffffffffffffffff", "hits", "\"add\"", "Player::hit", "health", "twice", "game.exe", "rsp:Player.health", "[rsp]", "word [rsp+2]", "arg(5)", "\"cf\"", "cf", "0"];
        if deep == 0 || self.below(5) == 0 {
            return self.pick(&atoms).into();
        }
        let x = self.question(deep - 1);
        match self.below(8) {
            0 => format!("({x})"),
            1 => format!("{}{x}", self.pick(&["!", "~", "-", "+", "- -"])),
            2 => format!("{} [1000 + ({x}) % f8]", self.pick(&["byte", "dword", "", "qword ptr"])),
            3 => format!("changed({x})"),
            4 => format!("(text({x}) {} {})", self.pick(&["==", "!=", "~", "<"]), self.pick(&["\"add\"", "key", "text(rsp)", "\"\""])),
            _ => {
                let op = self.pick(&["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", "==", "!=", "<", ">", "<=", ">=", "&&", "||"]);
                format!("{x} {op} {}", self.question(deep - 1))
            }
        }
    }
}

/// A scope that knows names by itself, to compare with a question whose names were replaced.
struct Knowing(Fake);

impl Scope for Knowing {
    fn name(&self, name: &str) -> Option<Value> {
        self.0.name(name).or_else(|| match names(name)? {
            Named::Number(v) => Some(NUMBER(v.into())),
            Named::In { rva, .. } => Some(NUMBER(0x40_0000 + rva as u128)),
            Named::Is(a) => a.value(self).ok(),
            Named::Field { .. } => None,
        })
    }
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.0.read(va, out)
    }
    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        match (what, x) {
            (Func::Field(path), Value::Number { v, .. }) if path == "Player.health" => {
                let mut b = [0; 4];
                (self.read(*v as u64 + 8, &mut b) == 4).then(|| Value::Number { v: u32::from_le_bytes(b).into(), bytes: 4 })
            }
            _ => self.0.call(what, x),
        }
    }
    fn before(&self) -> Option<&dyn Scope> {
        self.0.before()
    }
}

#[test]
fn lowering_and_writing_keep_the_value() {
    let mut plain = Fake::new(64);
    plain.names.push(("game.exe", NUMBER(0x40_0000)));
    let mut knowing = Knowing(Fake::new(64));
    knowing.0.names.push(("game.exe", NUMBER(0x40_0000)));
    for s in [&mut plain, &mut knowing.0] {
        s.put(0x1020, b"add\0");
    }
    let mut rng = Rng(7);
    let (mut answers, mut none) = (0, 0);
    for _ in 0..60_000 {
        let text = rng.question(4);
        let ask = Ask::parse(&text, 64).unwrap_or_else(|e| panic!("{text}: {e}"));
        let low = ask.lower(&names).unwrap_or_else(|e| panic!("{text}: {e}"));
        let value = low.value(&plain);
        // A quoted "cf" is a register's name, which only `lower` can tell apart.
        if !text.contains("\"cf\"") {
            let known = ask.value(&knowing);
            assert_eq!(known.is_ok(), value.is_ok(), "{text}\n{known:?}\n{value:?}");
            if known.is_ok() {
                assert_eq!(known, value, "{text}");
            }
        }
        match value {
            Ok(_) => answers += 1,
            Err(_) => none += 1,
        }
        for a in [&ask, &low] {
            let written = a.text();
            let again = Ask::parse(&written, 64).unwrap_or_else(|e| panic!("{text} became {written}: {e}"));
            assert_eq!(again.text(), written, "{text}");
            assert_eq!(again.lower(&names).unwrap().value(&plain).ok(), low.value(&plain).ok(), "{text} became {written}");
        }
    }
    println!("{answers} questions with an answer, {none} without");
    assert!(answers > 20_000);
}

#[test]
fn nothing_typed_makes_it_panic() {
    let pieces = [
        "(", ")", "[", "]", "{", "}", "\"", "\\", ":", "::", "::~", "!", "=", "==", "~", "-", "+", "*", "/", "%", "<<", ">>", "<", "&&", "||", "|", ",", ".", "'", "#", "0n", "0x", "h", "_", "`", " ", "\t", "\u{A0}",
        "rcx", "ah", "r8", "byte", "ptr", "qword", "text", "text(", "arg(", "changed(", "module(", "hits", "said", "error", "result", "5", "ffffffffffffffffffffffffffffffff", "add", "é", "😀", "\0", "Player", "Player.health", "a.dll", "a!b", "health", "round",
    ];
    let mut scopes = [Fake::new(64), Fake::new(32)];
    for s in &mut scopes {
        s.names.extend([("said", Value::Text("é😀 text".into())), ("result", Value::Nothing), ("error", NUMBER(u128::MAX))]);
        s.before = Some(Box::new(Fake::new(s.bits)));
    }
    let mut rng = Rng(99);
    let mut read = 0;
    for _ in 0..150_000 {
        let mut text = if rng.below(3) == 0 { rng.question(3) } else { String::new() };
        for _ in 0..rng.below(12) {
            let at = text.floor_char_boundary(rng.below(text.len() + 1));
            text.insert_str(at, rng.pick(&pieces));
        }
        let s = &scopes[rng.below(2)];
        let inside = |e: &Mistake| assert!(e.at.start <= e.at.end && text.get(e.at.clone()).is_some() && !e.text.is_empty(), "{text}: {e:?}");
        match Ask::parse(&text, s.bits) {
            Ok(a) => {
                read += 1;
                let _ = a.value(s);
                match a.lower(&names) {
                    Ok(l) => drop(l.value(s)),
                    Err(e) => inside(&e),
                }
                let written = a.text();
                assert_eq!(Ask::parse(&written, s.bits).map(|a| a.text()), Ok(written), "{text}");
            }
            Err(e) => inside(&e),
        }
        match Template::parse(&text, s.bits) {
            Ok(t) => {
                t.write(s);
                if let Err(e) = t.lower(&names) {
                    inside(&e);
                }
            }
            Err(e) => inside(&e),
        }
    }
    println!("{read} of 150000 could be read");
    assert!(read > 10_000);
}

#[test]
fn long_and_deep_questions_need_little() {
    // The window's thread has 1 MB of stack, and much of it is in use by then.
    let small = std::thread::Builder::new().stack_size(512 << 10).spawn(|| {
        let mut s = Fake::new(64);
        s.before = Some(Box::new(Fake::new(64)));
        for one in ["(", "[", "!", "-", "text(", "changed(", "1+(", "\"", "rcx:", "{", "1+", "0 || ", "\\"] {
            assert!(Ask::parse(&one.repeat(100_000), 64).is_err(), "{one}");
            let _ = Template::parse(&format!("{{{}", one.repeat(100_000)), 64);
        }
        assert!(Ask::parse(&format!("0{}", "+1".repeat(100_000)), 64).unwrap_err().text.contains("too long"));
        // The longest and deepest that can be read.
        let long = format!("1{}", "+1".repeat(255));
        let ask = Ask::parse(&long, 64).unwrap();
        assert_eq!((s.number(&long), ask.text().len()), (256, long.len()));
        let fields = Ask::parse(&format!("rsp{}", ":Player.name".repeat(300)), 64).unwrap();
        assert_eq!(fields.lower(&names).unwrap().value(&s), Ok(NUMBER(0x1000 + 300 * 0x10)));
        let next = Ask::parse(&format!("rsp{}", ":Player.next".repeat(300)), 64).unwrap();
        assert!(next.lower(&names).unwrap().value(&s).is_err());
        assert_eq!(fields.text().len(), 3 + 300 * 12);
        let changed = format!("{}rcx{}", "changed(".repeat(60), ")".repeat(60));
        s.asked.set(0);
        assert!(s.ask(&changed).is_ok());
        assert!(s.asked.get() < 100, "{}", s.asked.get());
    });
    small.unwrap().join().unwrap();
}

#[test]
fn a_hit_costs_next_to_nothing() {
    let s = Fake::new(64);
    for text in ["rcx == 5 && [rsp+8] != 0", "ecx == 1234 && dword [rsp+8] == 5 || hits > 0n10", "text(rsp + 40) == \"secret\"", "changed([rsp+8])"] {
        let ask = lowered(text).unwrap();
        let start = Instant::now();
        for _ in 0..100_000 {
            let _ = std::hint::black_box(ask.holds(&s));
        }
        let one = start.elapsed() / 100_000;
        println!("{one:?} for {text}");
        assert!(one < Duration::from_micros(20), "{text}: {one:?}");
    }
}

// ---- texts with questions in them

#[test]
fn templates() {
    let mut s = Fake::new(64);
    s.put(0x1020, b"a.cfg\0");
    let write = |text: &str| Template::parse(text, 64).unwrap().lower(&names).unwrap().write(&s);
    assert_eq!(write("opened {text(rsp+20)}, {rcx}"), "opened a.cfg, 1234");
    assert_eq!(write("{ health }{twice&ff}"), "F0E0D0C0B0A090810");
    assert_eq!(write("a {{b}} } {{{rcx}}}"), "a {b} } {1234}");
    assert_eq!(write("{[0]} and {text(0)}, é"), "? and ?, é");
    assert_eq!(write("{key ~ \"}\"} {key}"), "0 a.cfg");
    assert_eq!((write(""), write("  spaces  ")), ("".into(), "  spaces  ".into()));
    for (text, at, part) in [("é {rcx", 7..7, "}"), ("x {}", 3..4, "'}'"), ("{rcx = 5}", 5..6, "=="), ("{rcx 5}", 5..6, "'5'"), ("{", 1..1, "missing")] {
        let e = Template::parse(text, 64).unwrap_err();
        assert_eq!(e.at, at, "{text}: {e}");
        assert!(e.text.contains(part), "{text}: {e}");
    }
    let e = Template::parse("ab {rcx} {nope}", 64).unwrap().lower(&names).unwrap_err();
    assert_eq!(e.at, 10..14);
    // However often it asks for something long, a line has an end.
    s.names.push(("said", Value::Text("é".repeat(5000))));
    assert!(Template::parse(&"{said}".repeat(1000), 64).unwrap().write(&s).len() <= 1 << 16);
}

/// 1 and 0 are the answers to comparisons, and ordinary numbers as well.
#[test]
fn what_is_answered_with_yes_or_no() {
    for text in ["rcx == 2A", "rcx != 0", "rcx < 1 || rdx", "!rcx", "changed(rcx)", "text(rcx) ~ \"a\"", "(rcx >= 1)"] {
        assert!(Ask::parse(text, 64).unwrap().decides(), "{text}");
    }
    for text in ["rcx", "1", "0", "rcx & 1", "rcx - 1", "zf", "[rcx == 1]", "(rcx == 1) + 1", "text(rcx)", "~rcx"] {
        assert!(!Ask::parse(text, 64).unwrap().decides(), "{text}");
    }
}
