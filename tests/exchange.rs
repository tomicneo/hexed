//! Classes for other programs and from them: what is written is compiled where there is a compiler, and
//! files of ReClass are made here, whole and broken.
use hexed::re::{
    source::amend::{self, Yours},
    types::{Def, Field, Kind, Prim, Type, TypeLib, Types, emit::{self, Emitted, Lang}, parse, reclass, win32},
};
use std::{path::PathBuf, process::Command, sync::Arc};

mod common;

fn library(source: &str, ptr: u8) -> Types {
    let (lib, problems) = parse::lenient("Yours", source, ptr, &Types::default());
    assert!(problems.is_empty(), "{problems:?}");
    Types { libs: vec![Arc::new(lib)] }
}

fn silent(_: &str, _: u32) -> Option<String> {
    None
}

fn scratch(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("exchange-{}-{name}", std::process::id()))
}

/// Lines of the text at the first complaints, so that a failure can be read.
fn complaints(text: &str, said: &str, line: impl Fn(&str) -> Option<usize>) -> String {
    let lines: Vec<&str> = text.lines().collect();
    said.lines().filter(|l| l.contains("error")).take(8).map(|l| format!("{l}\n    {}", line(l).and_then(|n| lines.get(n - 1)).unwrap_or(&""))).collect::<Vec<_>>().join("\n")
}

/// What a real compiler says. `false` without one.
fn compiled(what: &str, text: &str, lang: Lang, ptr: u8) -> bool {
    let path = scratch(&format!("{what}.{}", match lang { Lang::C => "c", Lang::Cpp => "cpp", Lang::Rust => "rs", Lang::CSharp => "cs" }));
    std::fs::write(&path, text).unwrap();
    let mut tool = match lang {
        Lang::Rust => {
            let mut c = Command::new("rustc");
            c.args(["--edition", "2024", "--crate-type", "lib", "--emit", "metadata", "-D", "warnings", "--out-dir"]).arg(env!("CARGO_TARGET_TMPDIR"));
            c
        }
        Lang::CSharp => {
            // The one that comes with Windows.
            let csc = PathBuf::from(std::env::var("windir").unwrap_or_default()).join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
            if !csc.exists() {
                eprintln!("NOT TESTED: no csc.exe");
                return false;
            }
            let mut c = Command::new(csc);
            c.args(["/nologo", "/unsafe", "/target:library", "/codepage:65001", "/nowarn:0169,0649", if ptr == 8 { "/platform:x64" } else { "/platform:x86" }]).arg(format!("/out:{}", scratch("cs.dll").display()));
            c
        }
        _ => {
            let target = if ptr == 8 { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" };
            let Some(mut c) = cc::windows_registry::find(target, "cl.exe") else {
                eprintln!("NOT TESTED: no cl.exe for {target}");
                return false;
            };
            c.args(["/nologo", "/Zs", "/W3", "/utf-8", if lang == Lang::C { "/std:c11" } else { "/std:c++17" }]);
            c
        }
    };
    let out = tool.arg(&path).output().unwrap();
    let _ = std::fs::remove_file(scratch("cs.dll"));
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_file(&path);
    let line = |l: &str| l.split(['(', ')']).nth(1)?.split(',').next()?.parse().ok();
    assert!(out.status.success(), "{what} {lang:?} {ptr}\n{}\n{said:.3000}\n{text:.6000}", complaints(text, &said, line));
    true
}

const GAME: &str = "
enum State : uint8_t { IDLE, RUNNING = 5, DEAD = 0xFF };
enum Mode { FIRST = -1, SECOND, THIRD };
struct Vec { float x, y, z; };
class Creature { public: virtual void die(); int id; char kind; };
struct Weapon;
typedef float Damage;
class Player : public Creature {
    double when;
    char name[17];
    State state;
    Mode mode;
    Vec pos[2];
    unsigned a : 3;
    unsigned b : 5;
    unsigned : 4;
    unsigned c : 9;
    union { int whole; struct { short low, high; }; } mix;
    union { float f; Damage damage; };
    Weapon *weapon;
    void (*call)(int);
    Player *others[4];
    int (*table)[3];
    GUID guid;
    wchar_t title[8];
    bool alive;
    time64_t born;
    BOOL old;
};
#pragma pack(push, 1)
struct Tight { char c; double d; short s; Vec v; };
#pragma pack(pop)
struct __declspec(align(16)) Wide { int x; };
struct Holder { char c; Wide w; Tight t; };
struct Text { int n; char data[]; };
struct Bits { unsigned short a : 9; unsigned short b : 9; unsigned char c : 1; unsigned long long d : 40; unsigned e : 1; };
union Either { int i; double d; char c[13]; };
struct Empty {};
struct Stiff : Wide { char c; };
struct Other : Tight, Vec { int i; };
struct Nested { struct { char x; struct { int deep; } in; } list[3]; Either e; };
";
const ALL: [&str; 11] = ["Player", "Stiff", "Other", "Tight", "Holder", "Text", "Bits", "Either", "Empty", "Nested", "Creature"];

fn spots(types: &Types, name: &str) -> (u32, Vec<(String, u32)>) {
    fn go(types: &Types, d: &Def, path: &str, base: u32, out: &mut Vec<(String, u32)>) {
        let (Kind::Struct(all) | Kind::Union(all)) = &d.kind else { return };
        for f in all {
            let own = format!("{path}{}", f.name);
            match types.strip(&f.ty) {
                Type::Named(n) if matches!(types.get(n).map(|d| &d.kind), Some(Kind::Struct(_) | Kind::Union(_))) => go(types, types.get(n).unwrap(), &if f.name.is_empty() { path.into() } else { own + "." }, base + f.offset, out),
                _ => out.push((own, base + f.offset)),
            }
        }
    }
    let d = types.get(name).unwrap_or_else(|| panic!("no {name}"));
    let mut out = vec![];
    go(types, d, "", 0, &mut out);
    out.retain(|(n, _)| !n.contains("padding_") && !n.contains("unknown_"));
    out.sort();
    (d.size, out)
}

#[test]
fn what_is_written_lies_the_same() {
    for ptr in [8, 4] {
        let types = library(GAME, ptr);
        let mut n = 0;
        for lang in [Lang::C, Lang::Cpp, Lang::Rust, Lang::CSharp] {
            let Emitted { text, left_out } = emit::emit(&types, &ALL, lang, &|c, at| (c == "Player" && at == 0x10).then(|| "seconds */ since\nthe start \\".into()));
            if ptr == 8 {
                println!("{text}\n{left_out:#?}\n");
            }
            if matches!(lang, Lang::C | Lang::Cpp) {
                // hexed reads it as it reads anything.
                let (lib, problems) = parse::lenient("Again", &text, ptr, &Types::default());
                assert!(problems.is_empty(), "{problems:?}\n{text}");
                let again = Types { libs: vec![Arc::new(lib)] };
                for name in ALL.into_iter().filter(|n| !["Player", "Creature", "Stiff", "Other"].contains(n)) {
                    assert_eq!(spots(&again, name), spots(&types, name), "{name} {lang:?} {ptr}\n{text}");
                }
                assert_eq!(again.get("Player").unwrap().size, types.get("Player").unwrap().size);
                assert_eq!(left_out, Vec::<String>::new());
            }
            if lang == Lang::Rust && ptr == 4 {
                continue;
            }
            n += compiled("game", &text, lang, ptr) as u32;
        }
        println!("{n} compiled for {ptr}");
    }
}

/// The bytes that fields without fields of their own are at, whatever they are called.
fn bytes_of(types: &Types, d: &Def) -> std::collections::BTreeSet<u32> {
    fn go(types: &Types, d: &Def, base: u32, out: &mut std::collections::BTreeSet<u32>, depth: u32) {
        let (Kind::Struct(all) | Kind::Union(all)) = &d.kind else { return };
        for f in all.iter().filter(|f| depth < 40 && !f.name.starts_with("unknown_") && types.size_of(&f.ty) > 0) {
            match types.strip(&f.ty) {
                Type::Named(n) => match types.get(n) {
                    Some(d) if matches!(d.kind, Kind::Struct(_) | Kind::Union(_)) => go(types, d, base + f.offset, out, depth + 1),
                    _ => _ = out.insert(base + f.offset),
                },
                _ => _ = out.insert(base + f.offset),
            }
        }
    }
    let mut out = Default::default();
    go(types, d, 0, &mut out, 0);
    out
}

/// Write all of these for others and for ourselves.
fn all_of(what: &str, types: &Types, roots: &[&str]) {
    let ptr = types.ptr();
    for lang in [Lang::C, Lang::Cpp, Lang::Rust, Lang::CSharp] {
        let Emitted { text, left_out } = emit::emit(types, roots, lang, &silent);
        println!("{what} {lang:?}: {} classes, {} lines, {} left out: {:?}", roots.len(), text.lines().count(), left_out.len(), &left_out[..left_out.len().min(12)]);
        if !(lang == Lang::Rust && ptr == 4) {
            compiled(what, &text, lang, ptr);
        }
        if matches!(lang, Lang::C | Lang::Cpp) {
            let (_, problems) = parse::lenient("Again", &text, ptr, &Types::default());
            assert!(problems.is_empty(), "{what} {lang:?}: {:?}", &problems[..problems.len().min(9)]);
        }
    }
    for all_bytes in [true, false] {
        let out = emit::declarations(types, roots, &silent, &|_| false, &|_| false, all_bytes);
        let text = out.text();
        let (lib, problems) = parse::lenient("Again", &text, ptr, &Types::default());
        assert!(problems.is_empty(), "{what}: {:?}", &problems[..problems.len().min(9)]);
        let again = Types { libs: vec![Arc::new(lib)] };
        println!("{what}: {} written for ourselves, {} left out: {:?}", out.all.len(), out.left_out.len(), &out.left_out[..out.left_out.len().min(12)]);
        for (was, name, text) in &out.all {
            let (a, b) = (types.get(was).unwrap(), again.get(name).unwrap_or_else(|| panic!("{name} is not there\n{text}")));
            assert_eq!(a.size.max(1), b.size.max(1), "{was}\n{text}");
            if out.left_out.is_empty() {
                assert_eq!(bytes_of(types, a), bytes_of(&again, b), "{was} {all_bytes}\n{text}");
            }
        }
    }
}

#[test]
fn everything_of_windows_can_be_written() {
    for ptr in [8, 4] {
        let types = Types { libs: vec![win32::lib(ptr)] };
        let roots: Vec<&str> = types.libs[0].defs.iter().filter(|d| !matches!(d.kind, Kind::Alias(_)) && d.size > 0).map(|d| &*d.name).collect();
        all_of("windows", &types, &roots);
    }
}

/// The names of Rust and of templates are none anywhere else.
#[test]
fn what_a_pdb_knows_can_be_written() {
    use hexed::{core::{buffer::Snapshot, jobs::Token}, re::image, re::sym::debug};
    let path = std::env::current_exe().unwrap();
    let data = std::fs::read(&path).unwrap();
    let image = Arc::new(image::parse(&data).unwrap());
    let snap = Snapshot::from_vec(data);
    let loaded = debug::load(&snap, &image, Some(&path), &Default::default(), &Token::default());
    let types = Types { libs: vec![loaded.types.expect("a PDB beside the test")] };
    let all: Vec<&Def> = types.libs[0].defs.iter().filter(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)) && d.size > 0).collect();
    println!("{} classes", all.len());
    let roots: Vec<&str> = all.iter().step_by(all.len() / 300 + 1).map(|d| &*d.name).collect();
    all_of("pdb", &types, &roots);
}

fn field(name: &str, ty: Type, offset: u32) -> Field {
    Field { name: name.into(), ty, offset, bits: None }
}

fn int() -> Type {
    Type::Prim(Prim::Int(4, true))
}

fn class(name: &str, size: u32, fields: Vec<Field>) -> Def {
    Def { name: name.into(), kind: Kind::Struct(fields), size, align: 4 }
}

/// Names of programs mean things in other languages, look the same once they are cleaned, or are no names at all.
#[test]
fn no_name_breaks_the_text() {
    let mut lib = TypeLib::new("game.pdb", 8);
    let named = |n: &str| Type::Named(n.into());
    lib.insert(class("std::pair<int,char *>", 8, vec![field("first", int(), 0), field("second", int(), 4)]));
    lib.insert(class("std::pair<int,char &>", 4, vec![field("first", int(), 0)]));
    lib.insert(class("a;}", 4, vec![field("x*/ int y;", int(), 0)]));
    lib.insert(class("Größe", 4, vec![field("naïve", int(), 0)]));
    let words = ["fn", "ref", "class", "namespace", "self", "Self", "string", "lock", "IN", "int", "9lives", "a b", "a-b", "", "_", "match", "u8", "event", "register", "near", "NULL", "typeof"];
    lib.insert(class("fn", words.len() as u32 * 4, words.iter().enumerate().map(|(i, w)| field(w, int(), i as u32 * 4)).collect()));
    lib.insert(Def { name: "Kind".into(), kind: Kind::Enum { flags: false, values: vec![("Player".into(), 1), ("None".into(), 0), ("a::None".into(), 2), ("default".into(), 3)] }, size: 4, align: 4 });
    lib.insert(Def { name: "Other".into(), kind: Kind::Enum { flags: true, values: vec![("None".into(), 0), ("ALL".into(), u64::MAX)] }, size: 8, align: 8 });
    // A field called like its type, and one like its class. Fields that share bytes, as a PDB tells of a union.
    lib.insert(class("Player", 40, vec![
        field("std::pair<int,char *>", named("std::pair<int,char *>"), 0),
        field("Player", int(), 8),
        field("Kind", named("Kind"), 12),
        field("other", named("Other"), 16),
        field("whole", Type::Prim(Prim::Int(8, false)), 24),
        field("low", int(), 24),
        field("high", int(), 28),
        field("next", Type::Pointer(Box::new(named("Nobody\nknows"))), 32),
    ]));
    let types = Types { libs: vec![Arc::new(lib)] };
    let roots: Vec<&str> = types.libs[0].defs.iter().map(|d| &*d.name).collect();
    for lang in [Lang::C, Lang::Cpp, Lang::Rust, Lang::CSharp] {
        let out = emit::emit(&types, &roots, lang, &|_, _| Some("*/ what \\\n#error \\".into()));
        assert_eq!(out.left_out, Vec::<String>::new());
        for name in ["std_pair_int_char", "std_pair_int_char_2"] {
            let word = if lang == Lang::Rust { format!("pub struct {name} {{") } else { format!("struct {name} {{").replace(" {", if lang == Lang::CSharp { "\n{" } else { " {" }) };
            assert!(out.text.contains(&word), "{lang:?} {word}\n{}", out.text);
        }
        assert!(out.text.contains("// std::pair<int,char &>"), "{}", out.text);
        compiled("names", &out.text, lang, 8);
    }
    let own = emit::declarations(&types, &roots, &silent, &|_| false, &|_| false, false);
    let y = Yours::read(&own.text(), &Types { libs: vec![win32::lib(8)] }, 8);
    assert!(y.problems().is_empty(), "{:?}\n{}", y.problems(), own.text());
    for (was, name, _) in &own.all {
        assert_eq!(y.types().get(name).unwrap().size, types.get(was).unwrap().size, "{name}");
    }
}

#[test]
fn what_cannot_be_written_is_said() {
    let types = library("typedef int Number; struct Head { int a; char tail[]; }; struct Holds { struct Head h; int b; };", 8);
    let out = emit::emit(&types, &["Number", "Nobody", "Holds"], Lang::Cpp, &silent);
    assert_eq!(out.left_out[..2], ["Number: It is no class", "Nobody: Nobody knows what is in it"]);
    assert!(out.left_out[2].starts_with("Head.tail: "), "{:?}", out.left_out);
    compiled("tail", &out.text, Lang::Cpp, 8);
    let none = emit::emit(&types, &[], Lang::Cpp, &silent);
    assert_eq!((none.text, none.left_out), (String::new(), vec![]));
}

/// "Copy to your types": one class, which goes on speaking of all that is known already.
#[test]
fn a_class_of_somebody_else_can_be_copied() {
    for ptr in [8, 4] {
        let types = Types { libs: vec![win32::lib(ptr)] };
        let y = Yours::read("struct Mine {\n    int a;\n};\n", &types, ptr);
        for name in ["PEB", "UNICODE_STRING", "CONTEXT", "RECT", "LIST_ENTRY", "EXCEPTION_RECORD"] {
            let out = emit::copied(&types, name, &silent);
            assert_eq!((out.all.len(), &out.left_out), (1, &vec![]), "{name}\n{}", out.text());
            let new = amend::append(&y, &out.text()).unwrap_or_else(|e| panic!("{name}: {e}\n{}", out.text())).new;
            let (size, was) = (new.class(&out.all[0].1).unwrap().size, types.get(&out.all[0].0).unwrap());
            assert_eq!(size, was.size, "{name}\n{}", out.text());
            assert_eq!(bytes_of(new.types(), new.types().get(&out.all[0].1).unwrap()), bytes_of(&types, was), "{name}");
        }
        // What is written for a compiler can be read as well.
        let c = emit::emit(&types, &["EXCEPTION_RECORD"], Lang::C, &silent);
        amend::append(&y, &c.text).unwrap_or_else(|e| panic!("{e}\n{}", c.text));
    }
}

/// The compiler lowers bases and the table of a packed class as it lowers any field.
#[test]
fn a_packed_class_has_its_base_where_the_compiler_has_it() {
    let source = "
#pragma pack(push, 1)
struct Table { virtual void f(); char a; int b; };
#pragma pack(pop)
struct Plain { char a; double d; };
#pragma pack(push, 2)
struct Based : Plain { char b; int c; };
#pragma pack(pop)
#pragma pack(push, 4)
struct Both : Table, Plain { virtual void g(); double c; };
#pragma pack(pop)
#pragma pack(push, 1)
struct After { char c; Based b; Table t; Both both; };
#pragma pack(pop)
struct Holder { char c; Based b; Table t; Both both; };";
    let mut n = 0;
    for ptr in [8, 4] {
        let types = library(source, ptr);
        let mut text = String::from("#include <stddef.h>\n");
        text += source;
        for name in ["Table", "Plain", "Based", "Both", "After", "Holder"] {
            let d = types.get(name).unwrap();
            text += &format!("static_assert(sizeof({name}) == {}, \"size of {name}\");\nstatic_assert(alignof({name}) == {}, \"alignment of {name}\");\n", d.size, d.align);
            let Kind::Struct(all) = &d.kind else { panic!() };
            for f in all.iter().filter(|f| !f.name.is_empty() && !f.name.starts_with("__")) {
                text += &format!("static_assert(offsetof({name}, {}) == {}, \"{name}.{0}\");\n", f.name, f.offset);
            }
        }
        n += compiled("packed", &text, Lang::Cpp, ptr) as u32;
    }
    println!("{n} compiled");
}

// ---- files of ReClass

/// A ZIP with one file, stored or packed.
fn zip(name: &str, data: &[u8], pack: bool) -> Vec<u8> {
    let body = if pack { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
    let two = |v: usize| (v as u16).to_le_bytes();
    let four = |v: usize| (v as u32).to_le_bytes();
    let common = [&two(20)[..], &two(0), &two(if pack { 8 } else { 0 }), &four(0), &four(crc32fast::hash(data) as usize), &four(body.len()), &four(data.len()), &two(name.len()), &two(0)].concat();
    let mut out = [&b"PK\x03\x04"[..], &common, name.as_bytes(), &body].concat();
    let at = out.len();
    let entry = [&b"PK\x01\x02"[..], &two(20), &common, &two(0), &two(0), &two(0), &four(0), &four(0), name.as_bytes()].concat();
    out.extend(&entry);
    out.extend([&b"PK\x05\x06"[..], &[0; 4], &two(1), &two(1), &four(entry.len()), &four(at), &two(0)].concat());
    out
}

fn net(inside: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!--ReClass.NET 1.2 by KN4CK3R-->\n<reclass version=\"65537\" type=\"x64\">\n{inside}\n</reclass>")
}

fn one(nodes: &str) -> String {
    net(&format!("<classes><class uuid=\"p\" name=\"Player\" comment=\"\" address=\"140000000\">{nodes}</class><class uuid=\"v\" name=\"Vec\"><node type=\"Vector3Node\" name=\"at\"/></class></classes>"))
}

fn read(xml: &str) -> reclass::Imported {
    reclass::read(xml.as_bytes(), 8, &|_| false).unwrap_or_else(|e| panic!("{e}\n{xml}"))
}

/// What was read as the user would have it, with every place of a class.
fn taken_in(i: &reclass::Imported, ptr: u8) -> Yours {
    let y = Yours::read("", &Types { libs: vec![win32::lib(ptr)] }, ptr);
    match amend::append(&y, &i.source) {
        Ok(a) => a.new,
        Err(e) => panic!("{e}\n{}", i.source),
    }
}

fn places(y: &Yours, class: &str) -> Vec<String> {
    y.class(class).unwrap().pieces.iter().map(|p| format!("{:X} {} {}", p.offset, p.size, p.name)).collect()
}

const FULL: &str = r#"<enums>
  <enum name="State" size="4" flags="false"><item name="Idle" value="0"/><item name="Down" value="-1"/></enum>
  <enum name="Flags" size="1" flags="true"><item name="A" value="1"/><item name="B" value="128"/></enum>
</enums>
<classes>
  <class uuid="p" name="Player" comment="who plays" address="&lt;game.exe&gt;+1234">
    <node type="VirtualMethodTableNode" name="N00000001" comment="" hidden="false"><method type="VirtualMethodNode" name="Update"/><method type="VirtualMethodNode" name="N0000"/></node>
    <node type="Hex64Node" name="N00000002" comment="" hidden="false"/>
    <node type="Hex32Node" name="N00000003" comment="" hidden="true"/>
    <node type="Hex32Node" name="N00000004" comment="goes up"/>
    <node type="Hex64Node" name="key"/>
    <node type="Int32Node" name="health" comment="0 &amp; dead"/>
    <node type="Int8Node" name="N00000006"/>
    <node type="DoubleNode" name="when"/>
    <node type="BoolNode" name="alive"/>
    <node type="NIntNode" name="n"/><node type="NUIntNode" name="u"/>
    <node type="ClassInstanceNode" name="pos" reference="v"/>
    <node type="Matrix3x4Node" name="view"/>
    <node type="Utf8TextNode" name="N00000010" length="15"/>
    <node type="UTF16TextNode" name="title" length="4"/>
    <node type="Utf8TextPtrNode" name="motd"/>
    <node type="PointerNode" name="target"><node type="ClassInstanceNode" name="N9" reference="p"/></node>
    <node type="PointerNode" name="N0000000A"/>
    <node type="PointerNode" name="lost"><node type="ClassInstanceNode" reference="nobody"/></node>
    <node type="ArrayNode" name="list" count="3"><node type="ClassInstanceNode" reference="v"/></node>
    <node type="ArrayNode" name="ptrs" count="2"><node type="PointerNode"><node type="Int32Node"/></node></node>
    <node type="EnumNode" name="state" reference="State"/>
    <node type="EnumNode" name="flags" reference="Flags"/>
    <node type="BitFieldNode" name="bits" bits="16"/>
    <node type="FunctionPtrNode" name="call" signature="void ()"/>
    <node type="UnionNode" name="N00000011"><node type="FloatNode" name="f"/><node type="Int64Node" name="i" comment="both"/></node>
    <node type="UnionNode" name="mix"><node type="FloatNode" name="f"/><node type="ClassInstanceNode" name="v" reference="v"/></node>
    <node type="ClassPtrArrayNode" name="old" count="2" reference="v"/>
  </class>
  <class uuid="v" name="Vec"><node type="Vector3Node" name="at"/></class>
  <class uuid="v2" name="Vec"><node type="Vector2Node" name="N0001"/></class>
  <class uuid="e" name="Empty Class!"></class>
</classes>"#;

#[test]
fn a_file_of_reclass_net_is_read() {
    let text = net(FULL);
    let plain = read(&text);
    for pack in [false, true] {
        let i = reclass::read(&zip("Data.xml", text.as_bytes(), pack), 8, &|_| false).unwrap();
        assert_eq!(i.source, plain.source);
    }
    println!("{}\n{:#?}", plain.source, plain.left_out);
    assert_eq!((plain.wide, plain.left_out.len()), (Some(true), 0), "{:?}", plain.left_out);
    assert_eq!(plain.objects.iter().map(|o| (&*o.ty, &*o.at)).collect::<Vec<_>>(), [("Player", "\"game.exe\"+0x1234")]);
    let y = taken_in(&plain, 8);
    assert_eq!(places(&y, "Player").join("\n"), "0 8 vtable\n8 12 unknown_8\n14 4 field_14\n18 8 key\n20 4 health\n24 1 field_24\n25 8 when\n2D 1 alive\n2E 8 n\n36 8 u\n3E 12 pos\n4A 48 view\n7A 15 text_7A\n89 8 title\n91 8 motd\n99 8 target\nA1 8 pointer_A1\nA9 8 lost\nB1 36 list\nD5 16 ptrs\nE5 4 state\nE9 1 flags\nEA 2 bits\nEC 8 call\nF4 8 \nFC 12 mix\n108 16 old");
    assert_eq!(y.names().collect::<Vec<_>>().len(), 4);
    for word in ["// who plays", "Update, ?", "// goes up", "0 & dead", "// void ()", "i: both", "Vec_2", "// Empty Class!", "Player *target", "void *lost", "Down = -1", "__bitmask Flags", "// Vec\n"] {
        assert!(plain.source.contains(word), "{word}\n{}", plain.source);
    }
    // Exported again it is the same for a compiler.
    let out = emit::emit(y.types(), &["Player"], Lang::Cpp, &silent);
    compiled("reclass", &out.text, Lang::Cpp, 8);
}

/// Tools before ReClass.NET had numbers for their types, and those have changed once.
#[test]
fn both_older_forms_are_read() {
    let file = |comment: &str, nodes: &str| format!("<?xml version=\"1.0\"?>\n{comment}<ReClass><TypeDef/><Class Name=\"Player\" Type=\"28\" Comment=\"\" Offset=\"0\" strOffset=\"400000\" Code=\"\">{nodes}</Class><Class Name=\"Vec\" strOffset=\"&lt;a.dll&gt;+10\"><Node Name=\"x\" Type=\"{}\" Size=\"4\"/></Class></ReClass>", if nodes.contains("T2016") { 13 } else { 11 });
    let node = |name: &str, ty: u32, size: u32, more: &str| format!("<Node Name=\"{name}\" Type=\"{ty}\" Size=\"{size}\" bHidden=\"0\" Comment=\"\" {more}/>");
    let old = [node("N0", 4, 4, ""), node("next", 7, 4, "Pointer=\"Player\""), node("pos", 1, 4, "Instance=\"Vec\""), node("name", 15, 16, ""), node("hp", 8, 4, ""), node("m", 22, 64, ""), "<Node Name=\"all\" Type=\"24\" Size=\"8\" Total=\"2\" Comment=\"\"><Array Name=\"Vec\" Type=\"1\" Size=\"4\"/></Node>".into(), node("raw", 18, 10, "")].concat();
    let new = [node("T2016", 5, 8, ""), node("next", 8, 8, "Pointer=\"Player\""), node("pos", 1, 4, "Instance=\"Vec\""), node("wide", 19, 16, ""), node("hp", 10, 4, ""), node("d", 14, 8, ""), "<Node Name=\"vt\" Type=\"26\" Size=\"8\" Comment=\"\"><Function Name=\"Run\"/></Node>".into()].concat();
    for (comment, nodes, ptr, places_in) in [
        ("<!--Reclass 2013-->", &old, 4, "0 4 unknown_0\n4 4 next\n8 4 pos\nC 16 name\n1C 4 hp\n20 64 m\n60 8 all\n68 10 raw"),
        ("", &old, 4, "0 4 unknown_0\n4 4 next\n8 4 pos\nC 16 name\n1C 4 hp\n20 64 m\n60 8 all\n68 10 raw"),
        ("<!--ReClass 2016-->", &new, 8, "0 8 T2016\n8 8 next\n10 4 pos\n14 16 wide\n24 4 hp\n28 8 d\n30 8 vt"),
        ("", &new, 8, "0 8 T2016\n8 8 next\n10 4 pos\n14 16 wide\n24 4 hp\n28 8 d\n30 8 vt"),
    ] {
        let text = file(comment, nodes);
        let i = reclass::read(text.as_bytes(), ptr, &|_| false).unwrap_or_else(|e| panic!("{e}\n{text}"));
        assert_eq!((i.wide, &i.left_out), (Some(ptr == 8), &vec![]), "{comment}");
        assert_eq!(places(&taken_in(&i, ptr), "Player").join("\n").replace("0 4 N0", "0 4 unknown_0"), places_in, "{}", i.source);
        assert_eq!(i.objects.iter().map(|o| &*o.at).collect::<Vec<_>>(), ["\"a.dll\"+0x10"]);
    }
    for (comment, nodes) in [("<!--Reclass 2016-->", &old), ("<!--Reclass 2013-->", &new), ("<!--Reclass 2030-->", &old), ("", &node("x", 9, 77, ""))] {
        assert_eq!(reclass::read(file(comment, nodes).as_bytes(), 8, &|_| false).err().as_deref(), Some("This version of ReClass is not known"), "{comment}");
    }
}

/// What nobody knows ends a class where its length is not known, and never moves what comes after.
#[test]
fn what_is_not_known_is_said() {
    let i = read(&one("<node type=\"Int32Node\" name=\"a\"/><node type=\"HoloNode\" name=\"b\"/><node type=\"Int32Node\" name=\"c\"/>"));
    assert_eq!(i.left_out, ["Player.b: HoloNode is not known here, so its class ends there"]);
    assert_eq!(places(&taken_in(&i, 8), "Player"), ["0 4 a"]);
    // In itself, over two corners.
    let i = read(&net("<classes><class uuid=\"a\" name=\"A\"><node type=\"Int32Node\" name=\"x\"/><node type=\"ClassInstanceNode\" name=\"b\" reference=\"b\"/></class><class uuid=\"b\" name=\"B\"><node type=\"ClassInstanceNode\" name=\"a\" reference=\"a\"/><node type=\"ClassInstanceNode\" name=\"none\" reference=\"zz\"/></class></classes>"));
    assert_eq!(i.left_out[0], "B.a: A cannot be in itself, so its class ends there");
    taken_in(&i, 8);
    let i = read(&one("<node type=\"ArrayNode\" name=\"big\" count=\"4000000000\"><node type=\"Matrix4x4Node\"/></node><node type=\"FunctionNode\" name=\"f\"/>"));
    assert!(i.left_out[0].starts_with("Player.big: It is too large"), "{:?}", i.left_out);
    // Names that would be more than names.
    let i = read(&one("<node type=\"Int32Node\" name=\"a;} int main() {\" comment=\"*/ x \\&#10;}; #error\"/><node type=\"Int32Node\" name=\"int\"/><node type=\"Int32Node\" name=\"int\"/><node type=\"Int32Node\" name=\"IN\"/>"));
    assert_eq!(places(&taken_in(&i, 8), "Player").len(), 4, "{}", i.source);
    // An address of the heap is worth nothing now.
    let i = read(&net("<classes><class uuid=\"a\" name=\"A\" address=\"1F4A0\"><node type=\"Int8Node\" name=\"x\"/></class><class uuid=\"b\" name=\"B\" address=\"[&lt;x y.dll&gt;+0x10]+8\"><node type=\"Int8Node\" name=\"x\"/></class></classes>"));
    assert_eq!((&*i.objects[0].at, &i.left_out[..]), ("[\"x y.dll\"+0x10]+0x8", &["A: Its address is one of another run".to_string()][..]));
}

#[test]
fn names_that_are_taken_get_another() {
    let i = reclass::read(one("<node type=\"PointerNode\" name=\"next\"><node type=\"ClassInstanceNode\" reference=\"p\"/></node><node type=\"ClassInstanceNode\" name=\"v\" reference=\"v\"/>").as_bytes(), 8, &|n| matches!(n, "Player" | "Player_2")).unwrap();
    assert!(i.source.contains("Player_3 *next;") && i.source.contains("} Player_3;") && i.source.contains("Vec v;"), "{}", i.source);
}

#[test]
fn hostile_files_are_refused_quickly() {
    let start = std::time::Instant::now();
    let no = |b: &[u8]| reclass::read(b, 8, &|_| false).err().unwrap_or_else(|| panic!("it was read: {:?}", String::from_utf8_lossy(&b[..b.len().min(200)])));
    let text = net(FULL);
    let whole = zip("Data.xml", text.as_bytes(), true);
    for cut in 0..whole.len() {
        no(&whole[..cut]);
    }
    for i in 0..whole.len() {
        let mut b = whole.clone();
        b[i] ^= 0xFF;
        let _ = reclass::read(&b, 8, &|_| false);
    }
    for cut in (0..text.len()).step_by(7).filter(|c| text.is_char_boundary(*c)) {
        no(&text.as_bytes()[..cut]);
    }
    assert_eq!(no(&zip("Other.xml", b"<reclass/>", false)), "This is no file of ReClass");
    // 80 MB of nothing, which take 80 KB.
    let bomb = zip("Data.xml", &vec![b' '; 80 << 20], true);
    assert!(bomb.len() < 200_000);
    assert_eq!(no(&bomb), "There are more than 64 MB in the file");
    assert_eq!(no(&vec![b' '; (16 << 20) + 1]), "The file is larger than 16 MB");
    assert_eq!(no(net(&"<a>".repeat(100_000)).as_bytes()), "The file is nested too deeply");
    assert_eq!(no(net(&"<a/>".repeat(200_001)).as_bytes()), "There are more than 200000 things in the file");
    let own = "The file declares things of its own, which is not read here";
    assert_eq!(no(b"<!DOCTYPE x [<!ENTITY a \"aaaa\">]><reclass/>"), own);
    assert_eq!(no(net("<classes><class name=\"&a;\"/></classes>").as_bytes()), own);
    assert_eq!(no(net("").replace("65537", "131073").as_bytes()), "This version of ReClass is not known");
    assert_eq!(no(b"MZ\x90\0"), "This is no file of ReClass");
    assert_eq!(no(b""), "This is no file of ReClass");
    // Many that are as they should be, from the file to the types of the user.
    let many = std::time::Instant::now();
    let nodes: String = (0..30).map(|i| format!("<node type=\"{}\" name=\"f{i}\"/>", ["Int32Node", "Hex64Node", "PointerNode"][i % 3])).collect();
    let i = read(&net(&format!("<classes>{}</classes>", (0..2000).map(|i| format!("<class uuid=\"{i}\" name=\"C{i}\">{nodes}</class>")).collect::<String>())));
    println!("2000 classes: {:?} and {} KB", many.elapsed(), i.source.len() >> 10);
    taken_in(&i, 8);
    println!("and taken in: {:?}", many.elapsed());
    // Each holds the next, and all of them twice.
    let chain: String = (0..20_000).map(|i| format!("<class uuid=\"{i}\" name=\"C{i}\"><node type=\"ClassInstanceNode\" name=\"a\" reference=\"{}\"/><node type=\"ClassInstanceNode\" name=\"b\" reference=\"{0}\"/></class>", i + 1)).collect();
    let i = read(&net(&format!("<classes>{chain}</classes>")));
    assert!(!i.left_out.is_empty());
    println!("{:?}", start.elapsed());
    assert!(start.elapsed().as_secs() < 40, "{:?}", start.elapsed());
}
