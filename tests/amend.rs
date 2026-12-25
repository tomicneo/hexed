//! Classes that somebody wrote, read and changed in their text.
use hexed::re::{
    source::amend::{self, Amended, At, Class, Expect, New, Op, Over, Piece, Refusal, What, Yours},
    types::{Types, parse, read, win32},
};

/// It is read in the background and shared.
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Yours>();
};

fn yours(text: &str) -> Yours {
    Yours::read(text, &Types::default(), 8)
}

fn at(offset: u32, len: u32, name: &str) -> At {
    At { offset, len, name: name.into() }
}

fn ty(offset: u32, len: u32, name: &str, ty: &str, over: Over) -> Op {
    Op::Type { at: at(offset, len, name), ty: ty.into(), over }
}

fn change(text: &str, class: &str, ops: &[Op]) -> Result<Amended, Refusal> {
    amend::amend(&yours(text), class, ops, &Expect::default())
}

/// The text after a change.
fn text(text: &str, class: &str, ops: &[Op]) -> String {
    change(text, class, ops).map_or_else(|e| format!("refused: {e}"), |a| a.new.source().to_string())
}

/// A class in one line: `0:4 id, 4:4 ?, 8:8 next`.
fn shown(c: &Class) -> String {
    fn go(p: &[Piece]) -> String {
        p.iter().map(|p| {
            let name = match p.what {
                What::Field => p.name.clone(),
                What::Unknown => format!("?{}", p.name),
                What::Gap => "-".into(),
                What::Base => format!("base {}", read::name(&p.ty)),
                What::Table => "table".into(),
            };
            let bits = p.bits.map_or(String::new(), |b| format!(" bits {}+{}", b.0, b.1));
            let inner = if p.inner.is_empty() { String::new() } else { format!(" {{{}}}", go(&p.inner)) };
            let comment = if p.comment.is_empty() { String::new() } else { format!(" //{}", p.comment) };
            format!("{:X}:{:X} {name}{bits}{inner}{comment}", p.offset, p.size)
        }).collect::<Vec<_>>().join(", ")
    }
    go(&c.pieces)
}

fn class(source: &str, name: &str) -> String {
    let c = yours(source).class(name).unwrap_or_else(|e| panic!("{e}: {source}"));
    format!("{}{}", shown(&c), c.locked.map_or(String::new(), |l| format!(" LOCKED {l}")))
}

/// A small class to work on.
const PLAYER: &str = "\
// The player.
typedef struct Player {
    void **vtable;
    int id; // who
    // How fast.
    float speed;
    BYTE unknown_10[8];
    int health; /* current */
    BYTE unknown_1C[0x24];
    struct Player *next;
} Player;
";

#[test]
fn a_class_is_read_with_where_everything_stands() {
    let y = yours(PLAYER);
    let c = y.class("Player").unwrap();
    assert_eq!(shown(&c), "0:8 vtable, 8:4 id //who, C:4 speed, 10:8 ?unknown_10, 18:4 health //current, 1C:24 ?unknown_1C, 40:8 next");
    assert_eq!((c.size, c.align, c.union, c.packed, c.locked), (0x48, 8, false, false, None));
    let decl: Vec<&str> = c.pieces.iter().map(|p| &PLAYER[p.decl.clone()]).collect();
    assert_eq!(decl, ["void **vtable;", "int id;", "float speed;", "BYTE unknown_10[8];", "int health;", "BYTE unknown_1C[0x24];", "struct Player *next;"]);
    assert!(PLAYER[c.range.clone()].starts_with("typedef struct") && PLAYER[c.range.clone()].ends_with("} Player;"));
}

#[test]
fn every_way_to_write_a_class_is_read() {
    let cases = [
        // A declaration alone is no second body.
        ("typedef struct Player Player;\nstruct Player { int a; };", "Player", "0:4 a"),
        ("typedef struct _P { int a; } P, *PP;", "P", "0:4 a"),
        ("typedef struct _P { int a; } P, *PP;", "_P", "0:4 a"),
        ("typedef struct { int a; } *PA;", "PA::struct", "0:4 a"),
        ("struct A { DWORD Count; WORD x[Count]; };", "A", "0:4 Count, 4:0 x"),
        // The class's own `x` comes before that of its base.
        ("struct B { char x; int y; };\nstruct D : B { short x; };", "D", "0:8 base B, 8:2 x, A:2 -"),
        ("struct B { int y; };\nclass D : public B { public: virtual void f(); int a; private: char c; void g() { int z; } static int s; };", "D", "0:8 table, 8:4 base B, C:4 a, 10:1 c, 11:7 -"),
        ("struct A { char c; int a, *b; short d[2][3]; };", "A", "0:1 c, 1:3 -, 4:4 a, 8:8 b, 10:C d, 1C:4 -"),
        ("struct A { int a : 3, b : 5; int c : 30; };", "A", "0:4 a bits 0+3, 0:4 b bits 3+5, 4:4 c bits 0+30"),
        ("struct A { int k; union { int i; float f; }; struct { char x; int y; } pos; };", "A", "0:4 k, 4:4  {4:4 i, 4:4 f}, 8:8 pos {8:1 x, 9:3 -, C:4 y}"),
        ("struct A { struct { char x; int y; } all[3]; enum { ON, OFF } state; };", "A", "0:18 all {0:1 x, 1:3 -, 4:4 y}, 18:4 state"),
        ("union U { int i; struct { short lo, hi; }; char b[4]; };", "U", "0:4 i, 0:4  {0:2 lo, 2:2 hi}, 0:4 b"),
        ("struct A { void (*call)(int, char *); int (*table[4])(void); };", "A", "0:8 call, 8:20 table"),
        ("#pragma pack(push, 1)\nstruct A { char c; int a; };\n#pragma pack(pop)", "A", "0:1 c, 1:4 a"),
        ("struct A { char pad_0008[4]; BYTE _pad4[4]; hex64 unknown_8; BYTE gap10[8]; int unknown_18; BYTE paddle[2]; };", "A", "0:4 ?pad_0008, 4:4 ?_pad4, 8:8 ?unknown_8, 10:8 ?gap10, 18:4 unknown_18, 1C:2 paddle, 1E:2 -"),
        ("struct A {\n int a; // one\n int b; /* two */ int c; /* goes\n on */ int d;\n int e, // five\n  f; // six\n};", "A", "0:4 a //one, 4:4 b //two, 8:4 c, C:4 d, 10:4 e //five, 14:4 f //six"),
        ("struct A { };", "A", "0:1 -"),
        ("struct __declspec(align(16)) A { int a; };", "A", "0:4 a, 4:C -"),
        ("namespace game { struct A { int a; }; }", "A", "0:4 a"),
    ];
    for (source, name, want) in cases {
        assert_eq!(class(source, name), want, "{source}");
    }
    let locked = [
        ("struct A {\n#ifdef _WIN64\n int a;\n#else\n int b;\n#endif\n};", "A", "0:4 a LOCKED Change this one in its text"),
        ("struct A { int a; };\nstruct A { int b; };", "A", "0:4 b LOCKED It is declared twice. Change it in the text"),
    ];
    for (source, name, want) in locked {
        assert_eq!(class(source, name), want, "{source}");
    }
}

#[test]
fn the_rest_works_when_a_line_does_not() {
    let y = yours("struct Broken { Nonsense x; };\nenum E { A, B };\nunion U { int i; };\ntypedef struct Fine Fine;\ntypedef struct Fine { int a; } Fine;\nstruct Fine2 { int a; } var;\n");
    assert_eq!(y.names().collect::<Vec<_>>(), ["Broken", "U", "Fine", "Fine2"]);
    assert_eq!(y.class("Broken").unwrap_err(), Refusal::Said("line 1: unknown type 'Nonsense'".into()));
    assert_eq!(y.class("Nobody").unwrap_err().to_string(), "There is no class Nobody");
    let a = amend::amend(&y, "Fine", &[ty(0, 4, "a", "float", Over::Refuse)], &Expect::default()).unwrap();
    assert!(a.new.source().contains("typedef struct Fine { float a; } Fine;") && a.new.source().starts_with("struct Broken { Nonsense x; };"));
}

/// The lines of `PLAYER` that a change takes away and puts there.
fn difference(ops: &[Op]) -> String {
    let new = text(PLAYER, "Player", ops);
    if new.starts_with("refused") {
        return new;
    }
    let (old, new): (Vec<&str>, Vec<&str>) = (PLAYER.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let part = |l: &[&str]| l[head..l.len() - tail].iter().map(|l| l.trim()).collect::<Vec<_>>().join(" | ");
    format!("{} => {}", part(&old), part(&new))
}

#[test]
fn each_operation_changes_only_its_own_lines() {
    use Over::*;
    let un = |from, len| Op::Unknown { from, len };
    let ins = |at, len| Op::Insert { at, len };
    let rem = |from, len| Op::Remove { from, len };
    let ren = |o, l, n: &str, name: &str| Op::Rename { at: at(o, l, n), name: name.into() };
    let com = |o, l, n: &str, text: &str| Op::Comment { at: at(o, l, n), text: text.into() };
    let cases: Vec<(Vec<Op>, &str)> = vec![
        // Types.
        (vec![ty(0x10, 8, "", "double", Refuse)], "BYTE unknown_10[8]; => double field_10;"),
        (vec![ty(0x10, 8, "", "int", Refuse)], "BYTE unknown_10[8]; => int field_10; | BYTE unknown_14[4];"),
        (vec![ty(0x14, 4, "", "float", Refuse)], "BYTE unknown_10[8]; => BYTE unknown_10[4]; | float field_14;"),
        (vec![ty(0x28, 8, "", "Player *", Refuse)], "BYTE unknown_1C[0x24]; => BYTE unknown_1C[0xC]; | Player *pointer_28; | BYTE unknown_30[0x10];"),
        (vec![ty(0x20, 8, "", "const char *", Refuse)], "BYTE unknown_1C[0x24]; => BYTE unknown_1C[4]; | const char *text_20; | BYTE unknown_28[0x18];"),
        (vec![ty(0x20, 8, "", "void (*)(int, float)", Refuse)], "BYTE unknown_1C[0x24]; => BYTE unknown_1C[4]; | void (*call_20)(int, float); | BYTE unknown_28[0x18];"),
        (vec![ty(0x1C, 4, "", "wchar_t[0x12]", Refuse)], "BYTE unknown_1C[0x24]; => wchar_t text_1C[0x12];"),
        (vec![ty(0x20, 8, "", "unsigned long long[2][2]", Refuse)], "BYTE unknown_1C[0x24]; => BYTE unknown_1C[4]; | unsigned long long field_20[2][2];"),
        (vec![ty(0x18, 4, "health", "float", Refuse)], "int health; /* current */ => float health; /* current */"),
        (vec![ty(0x18, 4, "health", "short", Refuse)], "int health; /* current */ | BYTE unknown_1C[0x24]; => short health; /* current */ | BYTE unknown_1A[0x26];"),
        (vec![ty(0x18, 4, "health", "double", Refuse)], "int health; /* current */ | BYTE unknown_1C[0x24]; => double health; /* current */ | BYTE unknown_20[0x20];"),
        (vec![ty(8, 4, "id", "int64_t", Refuse)], "refused: This would cover speed at +C"),
        (vec![ty(8, 4, "id", "int64_t", Cover)], "int id; // who | // How fast. | float speed; => int64_t id; // who | // How fast."),
        (vec![ty(8, 4, "id", "int[3]", Cover)], "int id; // who | // How fast. | float speed; | BYTE unknown_10[8]; => int id[3]; // who | // How fast. | BYTE unknown_14[4];"),
        (vec![ty(8, 4, "id", "int[3]", Shift)], "int id; // who | // How fast. | float speed; | BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => int id[3]; // who | // How fast. | float speed; | BYTE unknown_18[8]; | int health; /* current */ | BYTE unknown_24[0x24];"),
        (vec![ty(0x40, 8, "next", "Player *[2]", Refuse)], "struct Player *next; => Player *next[2];"),
        (vec![ty(0x48, 0, "", "int", Refuse)], "=> int field_48;"),
        (vec![ty(0x50, 0, "", "int", Refuse)], "=> BYTE unknown_48[8]; | int field_50;"),
        (vec![ty(0x10, 8, "", "void", Refuse)], "refused: It has no size"),
        (vec![ty(0x10, 8, "", "Player", Refuse)], "refused: Player cannot hold itself. A pointer to it can"),
        (vec![ty(0x10, 8, "", "Nope", Refuse)], "refused: Unknown type 'Nope'"),
        // Names and comments.
        (vec![ren(0x18, 4, "health", "hp")], "int health; /* current */ => int hp; /* current */"),
        (vec![ren(0x18, 4, "health", "")], "int health; /* current */ => int field_18; /* current */"),
        (vec![ren(0x18, 4, "health", "id")], "refused: There is a id already"),
        (vec![ren(0x18, 4, "health", "int")], "refused: int cannot be a name. Use letters, digits and _"),
        (vec![ren(0x18, 4, "health", "a;}")], "refused: a;} cannot be a name. Use letters, digits and _"),
        (vec![ren(0x10, 8, "", "mana")], "BYTE unknown_10[8]; => hex64 mana;"),
        (vec![ren(0x11, 1, "", "flag")], "BYTE unknown_10[8]; => BYTE unknown_10[1]; | hex8 flag; | BYTE unknown_12[6];"),
        (vec![ren(0x1C, 8, "", "odd")], "BYTE unknown_1C[0x24]; => BYTE odd[8]; | BYTE unknown_24[0x1C];"),
        (vec![com(0x18, 4, "health", "hit points")], "int health; /* current */ => int health; /* hit points */"),
        (vec![com(0x18, 4, "health", "")], "int health; /* current */ => int health;"),
        (vec![com(0xC, 4, "speed", "a */ int x; \\\nb \\")], "float speed; => float speed; // a * / int x; \\ b"),
        (vec![com(0x10, 8, "", "what")], "BYTE unknown_10[8]; => BYTE unknown_10[8]; // what"),
        (vec![com(0x20, 8, "", "what")], "BYTE unknown_1C[0x24]; => BYTE unknown_1C[4]; | hex64 unknown_20; // what | BYTE unknown_28[0x18];"),
        // Bytes.
        (vec![un(0x18, 4)], "BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => BYTE unknown_10[0x30];"),
        (vec![un(8, 4)], "int id; // who => BYTE unknown_8[4];"),
        (vec![un(8, 8)], "int id; // who | // How fast. | float speed; | BYTE unknown_10[8]; => BYTE unknown_8[0x10]; | // How fast."),
        (vec![un(8, 6)], "refused: That is in the middle of speed"),
        (vec![ins(0x14, 8)], "BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => BYTE unknown_10[0x10]; | int health; /* current */ | BYTE unknown_24[0x24];"),
        (vec![ins(0, 8)], "void **vtable; | int id; // who | // How fast. | float speed; | BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => BYTE unknown_0[8]; | void **vtable; | int id; // who | // How fast. | float speed; | BYTE unknown_18[8]; | int health; /* current */ | BYTE unknown_24[0x24];"),
        (vec![ins(0xA, 8)], "refused: That is in the middle of id"),
        (vec![ins(0x48, 0x40)], "=> BYTE unknown_48[0x40];"),
        (vec![rem(0x18, 4), rem(0x18, 4)], "BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => BYTE unknown_10[0x28];"),
        (vec![rem(0x10, 8)], "BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => int health; /* current */ | BYTE unknown_14[0x24];"),
        (vec![rem(0x1A, 4)], "refused: That is in the middle of health"),
        (vec![Op::Resize(0x50)], "=> BYTE unknown_48[8];"),
        (vec![Op::Resize(0x40)], "refused: next at +40 would be lost. Remove it first"),
        (vec![Op::Resize(0)], "refused: Nothing would be left of it"),
        // Many at once, and one after the other.
        (vec![Op::Fields([(0x10, "int", "a", ""), (0x14, "float", "", "fast"), (0x20, "char *", "a", "")].map(|(offset, ty, name, comment)| New { offset, ty: ty.into(), name: name.into(), comment: comment.into() }).to_vec())], "BYTE unknown_10[8]; | int health; /* current */ | BYTE unknown_1C[0x24]; => int a; | float field_14; // fast | int health; /* current */ | BYTE unknown_1C[4]; | char *a_2; | BYTE unknown_28[0x18];"),
        (vec![Op::Fields(vec![New { offset: 0x16, ty: "int".into(), name: "".into(), comment: "".into() }])], "refused: This would cover health at +18"),
        (vec![ty(0x10, 4, "", "int", Refuse), ren(0x10, 4, "field_10", "gold"), com(0x10, 4, "gold", "coins"), ty(0x14, 4, "", "int", Refuse)], "BYTE unknown_10[8]; => int gold; // coins | int field_14;"),
        (vec![ins(0x18, 8), rem(0x18, 8)], " => "),
        (vec![ren(0x99, 4, "health", "hp")], "refused: It was changed meanwhile. Look again"),
    ];
    all_same(cases.iter().map(|(ops, want)| (format!("{ops:?}"), difference(ops).trim().to_string(), want.trim().to_string())));
}

/// Says everything that is not as expected at once.
fn all_same(all: impl Iterator<Item = (String, String, String)>) {
    let wrong: Vec<String> = all.filter(|(_, got, want)| got != want).map(|(what, got, want)| format!("{what}\n  got  {got:?}\n  want {want:?}")).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_form_of_text_is_changed_in_its_own_style() {
    use Over::*;
    let ren = |o, l, n: &str, name: &str| Op::Rename { at: at(o, l, n), name: name.into() };
    let com = |o, l, n: &str, text: &str| Op::Comment { at: at(o, l, n), text: text.into() };
    let un = |from, len| Op::Unknown { from, len };
    let ins = |at, len| Op::Insert { at, len };
    let cases: Vec<(&str, Vec<Op>, &str)> = vec![
        // Line ends, tabs, all on one line.
        ("struct A {\r\n\tint a;\r\n\tint b;\r\n};\r\n", vec![ins(4, 4)], "struct A {\r\n\tint a;\r\n\tBYTE unknown_4[4];\r\n\tint b;\r\n};\r\n"),
        ("struct A { int a; int b; };", vec![ins(4, 4)], "struct A { int a;\n    BYTE unknown_4[4];\n    int b; };"),
        ("struct A { int a; };", vec![ins(4, 4)], "struct A { int a;\n    BYTE unknown_4[4];\n};"),
        ("struct A { int a; /* x */ int b; };", vec![com(0, 4, "a", "y"), com(4, 4, "b", "z")], "struct A { int a; /* y */ int b; /* z */ };"),
        ("struct A { int a, b; };", vec![com(4, 4, "b", "z")], "struct A { int a, b; /* z */ };"),
        ("struct A {\n    int a; /* goes\n    on */ int b;\n};", vec![com(0, 4, "a", "x")], "struct A {\n    int a; /* x */ /* goes\n    on */ int b;\n};"),
        ("struct A { };", vec![ty(0, 1, "", "int", Refuse)], "struct A {\n    int field_0;\n};"),
        ("struct A {\n};", vec![ty(0, 1, "", "int", Refuse)], "struct A {\n    int field_0;\n};"),
        ("struct A { // all of it\n    // the first\n    int a;\n};", vec![ins(0, 4)], "struct A { // all of it\n    BYTE unknown_0[4];\n    // the first\n    int a;\n};"),
        ("struct A {\n    int /* in */ a;\n};", vec![ty(0, 4, "a", "float", Refuse)], "struct A {\n    /* in */ float a;\n};"),
        // Several names in one statement.
        ("struct A {\n    int a, *b, c[2]; // all\n};", vec![ty(0, 4, "a", "float", Refuse)], "struct A {\n    float a;\n    int *b;\n    int c[2]; // all\n};"),
        ("struct A {\n    const int a, b; // all\n};", vec![un(0, 4)], "struct A {\n    BYTE unknown_0[4];\n    const int b; // all\n};"),
        ("struct A {\n    int a, // one\n        b; // two\n};", vec![ins(4, 4)], "struct A {\n    int a; // one\n    BYTE unknown_4[4];\n    int b; // two\n};"),
        ("struct A {\n    int a, b, c;\n};", vec![ren(4, 4, "b", "d")], "struct A {\n    int a, d, c;\n};"),
        ("struct A {\n    int a, b, c;\n};", vec![com(4, 4, "b", "d")], "struct A {\n    int a;\n    int b; // d\n    int c;\n};"),
        ("struct A {\n    void (*f)(int, int), *g;\n    int x;\n};", vec![Op::Remove { from: 0, len: 8 }], "struct A {\n    void *g;\n    int x;\n};"),
        // Holes that alignment leaves are written down only where it does not leave them any more.
        ("struct A {\n    char c;\n    int a;\n};", vec![ty(2, 1, "", "char", Refuse)], "struct A {\n    char c;\n    BYTE unknown_1[1];\n    char field_2;\n    int a;\n};"),
        ("struct A {\n    char c;\n    int a;\n};", vec![un(4, 4)], "struct A {\n    char c;\n    BYTE unknown_1[7];\n};"),
        ("struct A {\n    char c;\n    double d;\n    int a;\n};", vec![ty(8, 8, "d", "float", Refuse)], "struct A {\n    char c;\n    BYTE unknown_1[7];\n    float d;\n    BYTE unknown_C[4];\n    int a;\n    BYTE unknown_14[4];\n};"),
        ("struct A {\n    double d;\n    int a;\n};", vec![ins(8, 8)], "struct A {\n    double d;\n    BYTE unknown_8[8];\n    int a;\n};"),
        // What only works without alignment.
        ("int x;\nstruct A {\n    int a;\n    int b;\n};\nint y;\n", vec![ins(4, 1)], "int x;\n#pragma pack(push, 1)\nstruct A {\n    int a;\n    BYTE unknown_4[1];\n    int b;\n};\n#pragma pack(pop)\nint y;\n"),
        ("int x; struct A { char c; int a; }; int y;", vec![ins(0, 1)], "int x; \n#pragma pack(push, 1)\nstruct A {\n    BYTE unknown_0[1];\n    char c;\n    BYTE unknown_2[3];\n    int a; };\n#pragma pack(pop)\n int y;"),
        ("#pragma pack(push, 1)\nstruct A {\n    char c;\n    int a;\n};\n#pragma pack(pop)\n", vec![ins(0, 1)], "#pragma pack(push, 1)\nstruct A {\n    BYTE unknown_0[1];\n    char c;\n    int a;\n};\n#pragma pack(pop)\n"),
        ("struct A {\n    char a;\n    struct {\n        char x;\n        int y;\n    } pos;\n    int b;\n};\n", vec![ins(1, 1)], "#pragma pack(push, 1)\nstruct A {\n    char a;\n    BYTE unknown_1[4];\n    struct {\n        char x;\n        BYTE unknown_1[3];\n        int y;\n    } pos;\n    int b;\n};\n#pragma pack(pop)\n"),
        // Bases, tables, bits.
        ("struct B { int x; };\nstruct A : B {\n    int a;\n};", vec![ty(4, 4, "a", "float", Refuse), ins(4, 4)], "struct B { int x; };\nstruct A : B {\n    BYTE unknown_4[4];\n    float a;\n};"),
        ("struct B { int x; };\nstruct A : B {\n    int a;\n};", vec![ins(0, 4)], "refused: Change this one in its text"),
        ("struct B { int x; };\nstruct A : B {\n    int a;\n};", vec![un(0, 4)], "refused: Change this one in its text"),
        ("class A {\npublic:\n    virtual void f();\n    int a;\n};", vec![ins(8, 8)], "class A {\n    BYTE unknown_8[8];\npublic:\n    virtual void f();\n    int a;\n};"),
        ("class A {\npublic:\n    virtual void f();\n    int a;\n};", vec![ins(0, 8)], "refused: Change this one in its text"),
        ("struct A {\n    int a : 3; // low\n    int b : 5;\n    int c;\n};", vec![ren(0, 4, "b", "d"), com(0, 4, "a", ""), ins(4, 4)], "struct A {\n    int a : 3;\n    int d : 5;\n    BYTE unknown_4[4];\n    int c;\n};"),
        ("struct A {\n    int a : 3; // low\n    int b : 5;\n    int c;\n};", vec![un(0, 4)], "struct A {\n    BYTE unknown_0[4];\n    int c;\n};"),
        ("struct A {\n    int a : 3;\n};", vec![ty(0, 4, "a", "int", Refuse)], "refused: Change this one in its text"),
        // Unions, and structures that are spelled out.
        ("union A {\n    int i;\n    float f;\n};", vec![ty(0, 4, "f", "int", Refuse), ren(0, 4, "f", "j"), com(0, 4, "j", "x")], "union A {\n    int i;\n    int j; // x\n};"),
        ("union A {\n    int i;\n    float f;\n};", vec![ty(0, 4, "f", "short", Refuse)], "union A {\n    int i;\n    short f;\n};"),
        ("union A {\n    int i;\n    float f;\n};", vec![ty(0, 4, "f", "double", Refuse)], "refused: Change this one in its text"),
        ("union A {\n    int i;\n    float f;\n};", vec![ins(4, 4)], "refused: Change this one in its text"),
        ("struct A {\n    int k;\n    struct {\n        int x, y;\n    } pos;\n};", vec![ty(4, 4, "pos.x", "float", Refuse), ren(8, 4, "pos.y", "z"), ins(0, 4)], "struct A {\n    BYTE unknown_0[4];\n    int k;\n    struct {\n        float x;\n        int z;\n    } pos;\n};"),
        ("struct A {\n    struct {\n        int x;\n        int y;\n    } pos;\n};", vec![ty(0, 4, "pos.x", "short", Refuse)], "struct A {\n    struct {\n        short x;\n        BYTE unknown_2[2];\n        int y;\n    } pos;\n};"),
        ("struct A {\n    union {\n        int x;\n        float y;\n    };\n    int b;\n};", vec![ren(0, 4, "y", "b")], "refused: There is a b already"),
        ("struct A {\n    union {\n        int x;\n        float y;\n    };\n    int b;\n};", vec![ren(0, 4, "y", "z"), ren(4, 4, "b", "c")], "struct A {\n    union {\n        int x;\n        float z;\n    };\n    int c;\n};"),
        ("struct A {\n    struct { int x; struct { int y; } in; } pos;\n    enum { ON } state;\n    struct { int z; } *p;\n};", vec![ren(0, 8, "pos", "at"), ren(4, 4, "at.in", "out"), ren(8, 4, "state", "s"), ren(0x10, 8, "p", "q")], "struct A {\n    struct { int x; struct { int y; } out; } at;\n    enum { ON } s;\n    struct { int z; } *q;\n};"),
        ("struct A {\n    struct { int x; } a, b;\n};", vec![ren(0, 4, "a", "c")], "struct A {\n    struct { int x; } c, b;\n};"),
        ("struct A {\n    struct { int x; } a, b;\n};", vec![ty(4, 4, "b", "int", Refuse)], "refused: Change this one in its text"),
        ("struct A {\n    enum { ON, OFF } state;\n    int b;\n};", vec![ty(0, 4, "state", "int", Refuse)], "struct A {\n    int state;\n    int b;\n};"),
        ("struct A {\n    struct { int x; int y; } all[2];\n    int b;\n};", vec![ren(8, 4, "all.x", "z"), ty(0x10, 4, "b", "float", Refuse)], "struct A {\n    struct { int z; int y; } all[2];\n    float b;\n};"),
        // Names by the offset follow it, all others stay.
        ("struct A {\n    int a;\n    int field_4;\n    char pad_0008[4];\n    int field_20;\n};", vec![ins(0, 0x10)], "struct A {\n    BYTE unknown_0[0x10];\n    int a;\n    int field_14;\n    char pad_0018[4];\n    int field_20;\n};"),
        ("struct A {\n    int field_8;\n    int field_4;\n};", vec![ins(0, 4)], "struct A {\n    BYTE unknown_0[4];\n    int field_8;\n    int field_8_2;\n};"),
        ("struct A {\n    DWORD Count;\n    WORD x[Count];\n};", vec![ren(0, 4, "Count", "n")], "struct A {\n    DWORD n;\n    WORD x[n];\n};"),
        ("struct A {\n    LIST_ENTRY(A, links) links;\n};", vec![ren(0, 16, "links", "n")], "refused: LIST_ENTRY(A, links) uses it. Change it in the text"),
        ("struct A {\n#if 1\n    int a;\n#endif\n};", vec![ren(0, 4, "a", "b")], "refused: Change this one in its text"),
        ("struct A {\n    char pad1[3];\n    char c;\n};", vec![ty(1, 1, "", "char", Refuse)], "struct A {\n    char pad1[1];\n    char field_1;\n    BYTE unknown_2[1];\n    char c;\n};"),
        ("struct A { int a; BYTE unknown_4[4]; // note\n BYTE unknown_8[8]; };", vec![un(0, 4)], "struct A { BYTE unknown_0[4]; BYTE unknown_4[4]; // note\n BYTE unknown_8[8]; };"),
    ];
    all_same(cases.iter().map(|(source, ops, want)| (format!("{source:?} {ops:?}"), text(source, "A", ops), want.to_string())));
}

#[test]
fn others_stay_where_they_are() {
    // `P` could move closer to what is in front of it once `A` holds nothing that needs the alignment.
    let source = "struct A {\n    double d;\n};\nstruct P {\n    char c;\n    A a;\n};\n";
    let a = change(source, "A", &[Op::Unknown { from: 0, len: 8 }]).unwrap();
    assert_eq!(&**a.new.source(), "struct __declspec(align(8)) A {\n    BYTE unknown_0[8];\n};\nstruct P {\n    char c;\n    A a;\n};\n");
    assert_eq!((a.size, a.also.len()), (8, 0));
    // One that holds it grows with it, and so does what holds that.
    let source = "typedef struct A {\n    int a;\n} A, AS;\nstruct P {\n    AS a[2];\n    int b;\n};\nstruct Q { P p; };\nstruct R { P *p; };\n";
    let a = change(source, "A", &[Op::Insert { at: 4, len: 4 }]).unwrap();
    assert_eq!((a.size, a.also), (8, vec!["P".to_string(), "Q".into()]));
    assert_eq!(shown(&a.new.class("P").unwrap()), "0:10 a, 10:4 b");
    // A length that hangs on its size is nobody's business to change.
    let source = "struct A { int a; };\nstruct P { char c[sizeof(A)]; };\n";
    assert_eq!(change(source, "A", &[Op::Insert { at: 4, len: 4 }]).err().unwrap().to_string(), "Changing this would move other fields. Nothing was changed");
    // Only the class itself is held by others: a type defined in a field that goes away is spoken of.
    let source = "struct A {\n    struct In { int x; } in;\n    int b;\n};\nstruct P { In *p; };\n";
    assert_eq!(change(source, "A", &[Op::Unknown { from: 0, len: 4 }]).err().unwrap().to_string(), "Changing this would move other fields. Nothing was changed");
}

#[test]
fn a_change_goes_on_only_with_what_was_seen() {
    let y = yours(PLAYER);
    let try_it = |size, pieces: &[(u32, u32, &str)]| {
        let expect = Expect { size, pieces: pieces.iter().map(|p| (p.0, p.1, p.2.to_string())).collect() };
        amend::amend(&y, "Player", &[Op::Unknown { from: 0x18, len: 4 }], &expect).map(|a| a.size)
    };
    assert_eq!(try_it(Some(0x48), &[(0x18, 4, "health"), (0x20, 8, ""), (0x20, 8, "unknown_20")]), Ok(0x48));
    assert_eq!(try_it(Some(0x40), &[]), Err(Refusal::Stale));
    assert_eq!(try_it(None, &[(0x18, 4, "hp")]), Err(Refusal::Stale));
    assert_eq!(try_it(None, &[(0x18, 8, "health")]), Err(Refusal::Stale));
    assert_eq!(try_it(None, &[(0x14, 8, "")]), Err(Refusal::Stale));
}

#[test]
fn classes_come_and_go() {
    let empty = yours("");
    let a = amend::create(&empty, "Player", 0x40).unwrap();
    assert_eq!((&**a.new.source(), a.size), ("typedef struct Player {\n    BYTE unknown_0[0x40];\n} Player;\n", 0x40));
    let b = amend::create(&a.new, "Item", 8).unwrap();
    assert_eq!(&**b.new.source(), "typedef struct Player {\n    BYTE unknown_0[0x40];\n} Player;\n\ntypedef struct Item {\n    BYTE unknown_0[8];\n} Item;\n");
    let said = |r: Result<Amended, Refusal>| r.err().unwrap().to_string();
    assert_eq!(said(amend::create(&b.new, "Item", 8)), "There is a Item already");
    assert_eq!(said(amend::create(&b.new, "DWORD", 8)), "There is a DWORD already");
    assert_eq!(said(amend::create(&b.new, "a b", 8)), "a b cannot be a name. Use letters, digits and _");
    assert_eq!(said(amend::create(&b.new, "B", 0)), "It has no size");
    assert_eq!(said(amend::append(&b.new, "struct Item { int a; };")), "There is a Item already");
    assert_eq!(said(amend::append(&b.new, "\nstruct C {\n    Nope a;\n};")), "line 2: unknown type 'Nope'");
    assert_eq!(said(amend::append(&b.new, " \n")), "There is nothing to add");
    let c = amend::append(&b.new, "struct C { Item *i; Player p; };\ntypedef C *PC;\n").unwrap();
    assert_eq!((c.size, c.new.names().collect::<Vec<_>>()), (0x48, vec!["Player", "Item", "C"]));
    assert_eq!(said(amend::remove(&c.new, "Player")), "C holds it. Remove it there first");
    let d = amend::remove(&c.new, "Item").unwrap();
    assert_eq!((d.also, &**d.new.source()), (vec!["C".to_string()], "typedef struct Player {\n    BYTE unknown_0[0x40];\n} Player;\n\nstruct C { Item *i; Player p; };\ntypedef C *PC;\n"));
    // Behind a brace that is never closed nothing can be read, in front of it there is.
    let broken = yours("struct Broken {\n    int a;\n");
    let a = amend::create(&broken, "Player", 8).unwrap();
    assert_eq!(&**a.new.source(), "typedef struct Player {\n    BYTE unknown_0[8];\n} Player;\n\nstruct Broken {\n    int a;\n");
    // `\r\n` stays the end of a line.
    let a = amend::create(&yours("int a;\r\n"), "B", 8).unwrap();
    assert_eq!(&**a.new.source(), "int a;\r\n\r\ntypedef struct B {\r\n    BYTE unknown_0[8];\r\n} B;\r\n");
    // The packing that a change put there goes with it, and what is added does not pack the rest.
    let packed = text("struct A {\n    int a;\n    int b;\n};\n", "A", &[Op::Insert { at: 4, len: 1 }]);
    assert_eq!(&**amend::remove(&yours(&packed), "A").unwrap().new.source(), "");
    assert!(amend::append(&empty, "#pragma pack(push, 1)\nstruct A { char c; int a; };\n").is_err());
    assert_eq!(amend::free_name(&b.new, "Player"), "Player_2");
    assert_eq!(amend::free_name(&b.new, "Class_1"), "Class_1");
    assert_eq!(amend::free_name(&amend::create(&b.new, "Class_1", 8).unwrap().new, "Class_1"), "Class_2");
    assert_eq!(amend::free_name(&b.new, "std::pair<int,char *>"), "std_pair_int_char");
}

#[test]
fn a_new_name_goes_wherever_the_class_is_meant() {
    let source = "\
typedef struct Player Player; // a Player
typedef struct Player {
    Player *next; /* Player */
    struct Player **all;
    void (*hit)(Player *Player, int, const Player);
    char name[sizeof(Player *)];
    LIST_ENTRY(Player, next) links;
    Player();
} Player, *PPlayer;
struct Party { int Player; Player leader; PPlayer other; };
enum Kind { None, Player };
";
    let a = amend::rename(&yours(source), "Player", "Hero").unwrap();
    assert_eq!(&**a.new.source(), "\
typedef struct Hero Hero; // a Player
typedef struct Hero {
    Hero *next; /* Player */
    struct Hero **all;
    void (*hit)(Hero *Player, int, const Hero);
    char name[sizeof(Hero *)];
    LIST_ENTRY(Hero, next) links;
    Hero();
} Hero, *PPlayer;
struct Party { int Player; Hero leader; PPlayer other; };
enum Kind { None, Player };
");
    let said = |source: &str, new: &str| amend::rename(&yours(source), "Player", new).err().unwrap().to_string();
    assert_eq!(said("#define ME Player\nstruct Player { int a; };", "Hero"), "A #define uses Player. Change it in the text");
    assert_eq!(said("struct Hero { int a; };\nstruct Player { int a; };", "Hero"), "There is a Hero already");
    assert_eq!(said("struct Player { int a; };", "class"), "class cannot be a name. Use letters, digits and _");
    for (source, want) in [("typedef struct _Player { int a; struct { int b; } pos; } Player;", "typedef struct _Player { int a; struct { int b; } pos; } Hero;"), ("typedef struct player { int a; } Player;\nstruct P { struct player *p; };", "typedef struct Hero { int a; } Hero;\nstruct P { struct Hero *p; };")] {
        assert_eq!(&**amend::rename(&yours(source), "Player", "Hero").unwrap().new.source(), want);
    }
    all_same([("Player *[4]", "Hero *[4]"), ("struct Player", "struct Hero"), ("RVA(Player)", "RVA(Hero)"), ("LIST_ENTRY(Player, Player)", "LIST_ENTRY(Hero, Player)"), ("std::vector<Player>", "std::vector<Player>"), ("PlayerX *", "PlayerX *"), ("WORD[Player]", "WORD[Player]"), ("Game::Player", "Game::Player")].map(|(a, b)| (a.to_string(), amend::renamed(a, "Player", "Hero"), b.to_string())).into_iter());
    all_same([("x:Player.health", "x:Hero.health"), ("Player.health == 0", "Hero.health == 0"), ("[rcx+8]:Player.next:Player.health", "[rcx+8]:Hero.next:Hero.health"), ("\"Player.exe\"+3010", "\"Player.exe\"+3010"), ("Player.exe+3010", "Player.exe+3010"), ("text(x:Player.name) == \"Player.x\"", "text(x:Hero.name) == \"Player.x\""), ("Player::hit", "Player::hit"), ("a.Player.x", "a.Player.x"), ("Player + 1", "Player + 1"), ("game.exe!Player.x", "game.exe!Player.x"), ("\"open", "\"open")].map(|(a, b)| (a.to_string(), amend::renamed_ask(a, "Player", "Hero"), b.to_string())).into_iter());
}

#[test]
fn names_are_made_of_anything() {
    all_same([("std::pair<int,char *>", "std_pair_int_char"), ("game.exe!Player::`vftable'", "game_exe_Player_vftable"), ("3d", "_3d"), ("class", "class_"), ("a__b", "a__b"), ("***", ""), ("", ""), ("größe", "größe"), ("Vec<float> &", "Vec_float")].map(|(a, b)| (a.to_string(), amend::c_name(a), b.to_string())).into_iter());
    for (name, offset, yes) in [("unknown_18", 0x18, true), ("field_1c", 0x1C, true), ("pad_0008", 8, true), ("vtable_0", 0, true), ("pointer_18_2", 0x18, true), ("unknown_18", 0x20, false), ("health_18", 0x18, false), ("field_", 0, false), ("text_", 0, false), ("gap8", 8, true), ("field8", 8, false)] {
        assert_eq!(amend::automatic(name, offset), yes, "{name}");
    }
}

#[test]
fn pointers_are_as_wide_as_the_program() {
    let y = Yours::read("struct A {\n    void *p;\n    BYTE unknown_4[8];\n};", &Types::default(), 4);
    let a = amend::amend(&y, "A", &[ty(4, 4, "", "A *", Over::Refuse)], &Expect::default()).unwrap();
    assert_eq!(&**a.new.source(), "struct A {\n    void *p;\n    A *pointer_4;\n    BYTE unknown_8[4];\n};");
    // With what Windows calls its types, in the user's spelling.
    let known = Types { libs: vec![win32::lib(8)] };
    let y = Yours::read("struct A {\n    BYTE unknown_0[0x40];\n};", &known, 8);
    for (said, want) in [("DWORD", "DWORD field_0;"), ("UNICODE_STRING", "UNICODE_STRING field_0;"), ("unicode_string", "UNICODE_STRING field_0;"), ("RECT[2]", "RECT field_0[2];"), ("LIST_ENTRY *", "LIST_ENTRY *pointer_0;"), ("PVOID", "PVOID pointer_0;"), ("RVA(char[])", "RVA(char[]) field_0;"), ("LIST_ENTRY(A, x)", "LIST_ENTRY(A, x) field_0;"), ("unsigned  int", "unsigned  int field_0;"), ("void **", "void **vtable_0;"), ("struct A *", "struct A *pointer_0;"), ("char[8]", "char text_0[8];"), ("int[2] *", "int32_t (*pointer_0)[2];")] {
        let a = amend::amend(&y, "A", &[ty(0, 4, "", said, Over::Refuse)], &Expect::default()).map_or_else(|e| e.to_string(), |a| a.new.source().to_string());
        assert_eq!(a.lines().nth(1).unwrap_or(&a).trim(), want, "{said}");
    }
    assert_eq!(amend::others(y.types()).libs.len(), 1);
}

fn next(seed: &mut u32, n: u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) % n
}

/// Named fields with their places, and the size.
type Laid = (Vec<(u32, u32, String)>, u32);

fn laid(c: &Class) -> Laid {
    (c.pieces.iter().filter(|p| p.what == What::Field).map(|p| (p.offset, p.size, p.name.clone())).collect(), c.size)
}

const TYPES: [(&str, u32); 9] = [("char", 1), ("short", 2), ("int", 4), ("float", 4), ("double", 8), ("void *", 8), ("char *", 8), ("BYTE[3]", 3), ("Small", 12)];

/// Every case for itself, so that one that fails does not hide the others.
fn each(n: u32, mut f: impl FnMut(u32)) {
    let wrong: Vec<u32> = (0..n).filter(|&i| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(i))).is_err()).take(8).collect();
    assert!(wrong.is_empty(), "wrong: {wrong:?}");
}

/// A text with a class `A` in it, others that hold it, and all kinds of space and comments.
fn made(s: &mut u32) -> String {
    let end = ["\n", "\r\n"][next(s, 2) as usize];
    let room = ["    ", "\t", " "][next(s, 3) as usize];
    let mut out = format!("// Notes: struct A {{ int x; }};{end}struct Small {{ int a, b; char c; }};{end}");
    let packed = next(s, 5) == 0;
    if packed {
        out += &format!("#pragma pack(push, 1){end}");
    }
    let form = next(s, 3);
    out += ["struct A {", "typedef struct _A {", "typedef struct A {"][form as usize];
    let line = next(s, 6) == 0;
    out += if line { " " } else { end };
    for i in 0..1 + next(s, 9) {
        let mut said = match next(s, 9) {
            0 => format!("BYTE unknown_n{i}[{}];", 1 + next(s, 16)),
            1 => format!("int a{i}, *b{i};"),
            2 => format!("int a{i} : 3, b{i} : 9;"),
            3 => format!("struct {{ char x; {} y; }} n{i};", ["int", "double"][next(s, 2) as usize]),
            4 => format!("union {{ int u{i}; float v{i}; }};"),
            5 => format!("void (*f{i})(int, char *);"),
            _ => {
                let t = TYPES[next(s, 9) as usize].0;
                t.strip_suffix("[3]").map_or_else(|| format!("{t} f{i};"), |t| format!("{t} f{i}[3];"))
            }
        };
        said = said.replace("unknown_n", "pad_n");
        if line {
            out += &format!("{said}{}", [" ", " /* c */ "][next(s, 2) as usize]);
            continue;
        }
        if next(s, 5) == 0 {
            out += &format!("{room}// above {i}{end}");
        }
        out += &format!("{room}{said}{}{end}", ["", " // c", " /* c */", "  "][next(s, 4) as usize]);
    }
    out += ["};", "} A;", "} A, *PA;"][form as usize];
    out += end;
    if packed {
        out += &format!("#pragma pack(pop){end}");
    }
    out += &["".to_string(), format!("struct P {{ char c; A a; int d; }};{end}"), format!("struct P {{ A *a; }};{end}")][next(s, 3) as usize];
    out + "struct Broken { Nope x; };" + ["", end][next(s, 2) as usize]
}

/// What the arithmetic gives, or none where the change has to be refused.
fn worked_out(c: &Class, op: &Op) -> Option<Laid> {
    let (mut f, mut size) = laid(c);
    let first = c.pieces.iter().filter(|p| p.what != What::Gap && p.what != What::Unknown);
    let cut = |at: u32| first.clone().any(|p| p.offset < at && p.offset + p.size > at);
    let shift = |f: &mut Vec<(u32, u32, String)>, from: u32, by: i64| {
        for x in f.iter_mut().filter(|x| x.0 >= from) {
            let new = (x.0 as i64 + by) as u32;
            if amend::automatic(&x.2, x.0) {
                x.2 = format!("{}{new:X}", x.2.trim_end_matches(|c: char| c != '_'));
            }
            x.0 = new;
        }
    };
    match op {
        Op::Insert { at, len } => {
            if *at > size || cut(*at) {
                return None;
            }
            shift(&mut f, *at, *len as i64);
            size += len;
        }
        Op::Remove { from, len } => {
            let end = (from + len).min(size);
            if *from >= size || cut(*from) || cut(end) || *from == 0 && end == size {
                return None;
            }
            f.retain(|x| x.0 < *from || x.0 >= end);
            shift(&mut f, end, -((end - from) as i64));
            size -= end - from;
        }
        Op::Unknown { from, len } => {
            let end = (from + len).min(size);
            if *from >= size || cut(*from) || cut(end) {
                return None;
            }
            f.retain(|x| x.0 < *from || x.0 >= end);
        }
        Op::Resize(n) => {
            if *n == 0 || f.iter().any(|x| x.0 + x.1 > *n) {
                return None;
            }
            size = *n;
        }
        Op::Rename { at, name } => f.iter_mut().find(|x| x.2 == at.name)?.2 = name.clone(),
        Op::Comment { .. } => {}
        Op::Type { at, ty, over } => {
            let n = TYPES.iter().find(|t| t.0 == ty)?.1;
            let i = f.iter().position(|x| x.2 == at.name)?;
            if n > at.len && f.iter().any(|x| x.0 >= at.offset + at.len && x.0 < at.offset + n) {
                match over {
                    Over::Refuse => return None,
                    Over::Cover => f.retain(|x| x.0 < at.offset + at.len || x.0 >= at.offset + n),
                    Over::Shift => {
                        shift(&mut f, at.offset + at.len, (n - at.len) as i64);
                        size += n - at.len;
                    }
                }
            }
            f[i].1 = n;
            // Where it grows by itself, it ends where C ends it, which the test takes as it is.
            if at.offset + n > size {
                size = u32::MAX;
            }
        }
        Op::Fields(_) => return None,
    }
    Some((f, size))
}

/// A text without the lines that a change may put around a class.
fn unpacked(text: &str) -> String {
    text.replace("#pragma pack(push, 1)\r\n", "").replace("#pragma pack(push, 1)\n", "").replace("\r\n#pragma pack(pop)", "").replace("\n#pragma pack(pop)", "")
}

#[test]
fn any_change_gives_what_the_arithmetic_says() {
    let (mut done, mut refused, mut stuck) = (0, 0, vec![]);
    each(2000, |case| {
        let mut seed = 20261225 + case;
        let source = made(&mut seed);
        let mut y = yours(&source);
        for step in 0..1 + next(&mut seed, 4) {
            let c = y.class("A").unwrap_or_else(|e| panic!("{e}\n{}", y.source()));
            assert_eq!(c.locked, None, "{}", y.source());
            let s = &mut seed;
            let fields: Vec<&Piece> = c.pieces.iter().filter(|p| p.what == What::Field && !p.name.is_empty()).collect();
            // Mostly at the ends of pieces, else nearly everything would be refused.
            let place = |s: &mut u32| if next(s, 4) == 0 { next(s, c.size + 2) } else { c.pieces[next(s, c.pieces.len() as u32) as usize].offset };
            let row = |s: &mut u32| fields.get(next(s, fields.len().max(1) as u32) as usize).map(|p| at(p.offset, p.size, &p.name));
            let from = place(s);
            let op = match (next(s, 9), row(s)) {
                (0, _) => Op::Insert { at: from, len: 1 + next(s, 24) },
                (1, _) => Op::Remove { from, len: 1 + next(s, 24) },
                (2, _) => Op::Remove { from, len: place(s).saturating_sub(from).max(1) },
                (3, _) => Op::Unknown { from, len: place(s).saturating_sub(from).max(1) },
                (4, _) => Op::Resize(place(s) + next(s, 24)),
                (5, Some(at)) => Op::Rename { at, name: format!("r{case}_{step}") },
                (6, Some(at)) => Op::Comment { at, text: ["", "new", "*/ int evil; /*", "end \\"][next(s, 4) as usize].into() },
                (_, Some(at)) if fields.iter().any(|p| p.name == at.name && p.bits.is_none()) => Op::Type { at, ty: TYPES[next(s, 9) as usize].0.into(), over: [Over::Refuse, Over::Cover, Over::Shift][next(s, 3) as usize] },
                _ => Op::Insert { at: from, len: 8 },
            };
            let want = worked_out(&c, &op);
            let told = || format!("case {case}, {op:?}\n{}", y.source());
            let a = match amend::amend(&y, "A", std::slice::from_ref(&op), &Expect::default()) {
                Ok(a) => a,
                Err(e) => {
                    if want.is_some() {
                        stuck.push(format!("{e}: {}", told()));
                    }
                    refused += 1;
                    continue;
                }
            };
            done += 1;
            let new = a.new.class("A").unwrap();
            let want = want.unwrap_or_else(|| panic!("should be refused: {}\n{}", told(), a.new.source()));
            let got = laid(&new);
            assert!(got.0 == want.0 && (got.1 == want.1 || want.1 == u32::MAX), "{}\n{}\n got {got:X?}\nwant {want:X?}", told(), a.new.source());
            // Nothing outside the class, no comment on a line of its own.
            let (old, now) = (unpacked(&y.source()[..c.range.start]), unpacked(&a.new.source()[..new.range.start]));
            assert_eq!(old, now, "{}", told());
            assert_eq!(unpacked(&y.source()[c.range.end..]).trim_start(), unpacked(&a.new.source()[new.range.end..]).trim_start(), "{}", told());
            for l in y.source().lines().filter(|l| l.trim().starts_with("// above")) {
                assert!(a.new.source().lines().any(|n| n == l), "{l}: {}\n{}", told(), a.new.source());
            }
            assert_eq!(y.source().contains('\r'), a.new.source().replace("\r\n", "").contains('\n') ^ true && a.new.source().contains('\r'), "{}\n{:?}", told(), a.new.source());
            for name in ["Small", "P"] {
                if let (Ok(p), Ok(q)) = (y.class(name), a.new.class(name)) {
                    // Where it is so small a change that the hole behind it takes it, nothing in there moves.
                    let places = |c: &Class| (c.pieces.iter().filter(|p| p.what == What::Field).map(|p| (p.offset, p.name.clone())).collect::<Vec<_>>(), c.size);
                    assert!(a.also.contains(&name.to_string()) != (places(&p) == places(&q)), "{:?} {}", a.also, told());
                }
            }
            assert_eq!(y.problems().len(), a.new.problems().len());
            // And back.
            let back = match &op {
                Op::Insert { at, len } => Some(Op::Remove { from: *at, len: *len }),
                Op::Rename { at, name } => Some(Op::Rename { at: At { name: name.clone(), ..at.clone() }, name: at.name.clone() }),
                Op::Resize(n) if *n > c.size => Some(Op::Resize(c.size)),
                _ => None,
            };
            if let Some(back) = back {
                let b = amend::amend(&a.new, "A", std::slice::from_ref(&back), &Expect::default()).unwrap_or_else(|e| panic!("{e}: back from {}\n{}", told(), a.new.source()));
                assert_eq!(laid(&b.new.class("A").unwrap()), laid(&c), "back from {}\n{}", told(), a.new.source());
            }
            y = a.new;
        }
    });
    println!("{done} done, {refused} refused, {} of them although the arithmetic works", stuck.len());
    for s in stuck.iter().take(12) {
        println!("---- {s}");
    }
    assert!(done > 2000 && stuck.len() * 50 < done, "{done} {}", stuck.len());
}

/// All that can be asked of a text, whatever it is.
fn worn_out(source: &str) -> usize {
    let mut done = 0;
    for ptr in [4, 8] {
        let y = Yours::read(source, &Types::default(), ptr);
        let names: Vec<String> = y.names().map(Into::into).collect();
        for n in names.iter().take(20) {
            let Ok(c) = y.class(n) else { continue };
            let mut ops = vec![vec![Op::Insert { at: 0, len: 3 }], vec![Op::Insert { at: c.size, len: 8 }], vec![Op::Unknown { from: 0, len: c.size }], vec![Op::Remove { from: 0, len: 4 }], vec![Op::Resize(c.size + 5)]];
            for p in &c.pieces {
                assert!(source.get(p.decl.clone()).is_some());
                let row = at(p.offset, p.size, &p.name);
                ops.push(vec![Op::Type { at: row.clone(), ty: "int".into(), over: Over::Cover }]);
                ops.push(vec![Op::Rename { at: row.clone(), name: "fresh".into() }, Op::Comment { at: at(p.offset, p.size, "fresh"), text: "x".into() }]);
            }
            for ops in ops.iter().take(40) {
                let Ok(a) = amend::amend(&y, n, ops, &Expect::default()) else { continue };
                done += 1;
                assert!(c.locked.is_none(), "{source:?}");
                let new = a.new.class(n).unwrap();
                assert_eq!((new.locked, new.size), (None, a.size));
                assert_eq!(unpacked(&source[..c.range.start]).trim_end(), unpacked(&a.new.source()[..new.range.start]).trim_end(), "{source:?} {ops:?} {:?}", a.new.source());
                assert!(unpacked(a.new.source()).trim_end().ends_with(unpacked(&source[c.range.end..]).trim()), "{source:?} {ops:?} {:?}", a.new.source());
            }
            done += amend::remove(&y, n).is_ok() as usize + amend::rename(&y, n, "Fresh").is_ok() as usize;
        }
        done += amend::create(&y, "Fresh", 8).is_ok_and(|a| a.new.source().contains(source.trim_end_matches(['\r', '\n']))) as usize;
        let _ = (amend::free_name(&y, source), amend::c_name(source), amend::renamed(source, "a", "b"), amend::renamed_ask(source, "a", "b"));
    }
    done
}

#[test]
fn any_text_is_survived() {
    let bits = ["/*", "*/", "\"", "'", "\\", "\n", "#if 0\n", "#endif\n", "//", "é", "0x", "1", "{", "}", "int ", "b", " ", "\r\n", "#define ", "a", "::", "[", "]", "struct ", ";", "(", ")", ",", "typedef ", "union ", "*", ":", "enum ", "3", "struct A { int a; char b, c; };", "class B : A { virtual void f(); int x; };", "int x;", "BYTE unknown_0[8];", "}", ";", "#pragma pack(1)\n", "struct { int q; } w;"];
    let mut done = 0;
    each(3000, |case| {
        let mut seed = 7 + case;
        let n = 5 + next(&mut seed, 40);
        done += worn_out(&(0..n).map(|_| bits[next(&mut seed, bits.len() as u32) as usize]).collect::<String>());
    });
    // A text that makes sense, with something gone, twice or put in.
    each(2000, |case| {
        let mut seed = 70_007 + case;
        let mut t = if next(&mut seed, 2) == 0 { PLAYER.to_string() } else { made(&mut seed) };
        for _ in 0..1 + next(&mut seed, 3) {
            let i = next(&mut seed, t.len() as u32) as usize;
            let j = (i + next(&mut seed, 12) as usize).min(t.len());
            if !t.is_char_boundary(i) || !t.is_char_boundary(j) {
                continue;
            }
            match next(&mut seed, 3) {
                0 => t.replace_range(i..j, ""),
                1 => t.insert_str(i, &t[i..j].to_string()),
                _ => t.insert_str(i, bits[next(&mut seed, bits.len() as u32) as usize]),
            }
        }
        done += worn_out(&t);
    });
    // Bytes that are no text at all.
    each(500, |case| {
        let mut seed = 700_007 + case;
        let b: Vec<u8> = (0..200).map(|_| next(&mut seed, 256) as u8).collect();
        done += worn_out(&String::from_utf8_lossy(&b));
    });
    println!("{done} changes done");
    assert!(done > 5000, "{done}");
}

#[test]
fn a_flood_of_braces_is_survived_quickly() {
    let begun = std::time::Instant::now();
    for (what, n) in [("{", 1 << 20), ("struct A {", 1 << 17), ("struct A { int a; ", 1 << 16), ("(", 1 << 20), ("[", 1 << 20), ("/*", 1 << 19), ("struct {", 1 << 17), ("#if 1\n", 1 << 17), ("typedef ", 1 << 17)] {
        let all = what.repeat(n);
        let y = yours(&all);
        for name in y.names().map(String::from).collect::<Vec<_>>().iter().take(3) {
            let _ = y.class(name);
            let _ = amend::amend(&y, name, &[Op::Insert { at: 0, len: 4 }], &Expect::default());
        }
        let _ = amend::create(&y, "Fresh", 8);
        println!("{what:?} {n} after {:?}", begun.elapsed());
    }
    assert!(begun.elapsed().as_secs() < 60, "{:?}", begun.elapsed());
}

/// Thousands of fields cost no more than as many lines.
#[test]
fn large_classes_stay_quick() {
    let many: String = (0..4096).map(|i| format!("    int f{i};\n")).collect();
    let y = yours(&format!("struct A {{\n{many}    BYTE unknown_4000[0x4000];\n}};\n"));
    let begun = std::time::Instant::now();
    assert_eq!(y.class("A").unwrap().pieces.len(), 4097);
    let read = begun.elapsed();
    let all = (0..4096).map(|i| New { offset: 0x4000 + i * 4, ty: "float".into(), name: format!("g{i}"), comment: "c".into() }).collect();
    let a = amend::amend(&y, "A", &[Op::Fields(all)], &Expect::default()).unwrap();
    println!("taken apart in {read:?}, 4096 fields after {:?}", begun.elapsed());
    assert_eq!((a.size, a.new.class("A").unwrap().pieces.len()), (0x8000, 8192));
    assert!(begun.elapsed().as_secs() < 5);
}

/// For `commit::INLINE`. Only a release build says something: `cargo test --release --test amend how_long -- --ignored --nocapture`.
#[test]
#[ignore = "measures"]
fn how_long_it_takes() {
    let known = Types { libs: vec![win32::lib(8)] };
    for kb in [16, 32, 64, 128, 256, 512, 1024] {
        let mut text = String::new();
        let each = kb * 1024 / 500;
        for c in 0..500 {
            let start = text.len();
            text += &format!("typedef struct Class{c} {{\n    void **vtable; // functions of {c}\n    BYTE unknown_8[0x40];\n");
            let mut i = 0;
            while text.len() - start + 30 < each {
                text += &[format!("    int health{i}; // points\n"), format!("    float speed{i};\n"), format!("    struct Class{} *next{i};\n", (c + i) % 500), format!("    DWORD flags{i}; /* bits */\n")][i % 4];
                i += 1;
            }
            text += &format!("}} Class{c};\n\n");
        }
        let best = |f: &mut dyn FnMut()| (0..9).map(|_| { let t = std::time::Instant::now(); f(); t.elapsed().as_secs_f64() * 1000.0 }).collect::<Vec<_>>();
        let median = |mut v: Vec<f64>| { v.sort_by(f64::total_cmp); (v[4], v[8]) };
        let y = Yours::read(&text, &known, 8);
        let read = median(best(&mut || { std::hint::black_box(Yours::read(&text, &known, 8)); }));
        let op = [ty(8, 4, "", "int", Over::Refuse)];
        let usual = median(best(&mut || { std::hint::black_box(amend::amend(&y, "Class250", &op, &Expect::default()).unwrap()); }));
        let packs = median(best(&mut || { std::hint::black_box(amend::amend(&y, "Class250", &[Op::Insert { at: 8, len: 1 }], &Expect::default()).unwrap()); }));
        let rename = median(best(&mut || { std::hint::black_box(amend::rename(&y, "Class250", "Hero").unwrap()); }));
        println!("{:5} KB: read {:.2} ms (worst {:.2}), amend {:.2} ({:.2}), with packing {:.2} ({:.2}), rename {:.2} ({:.2})", text.len() / 1024, read.0, read.1, usual.0, usual.1, packs.0, packs.1, rename.0, rename.1);
    }
}

/// What this parser takes for a layout, its strict sibling takes as well.
#[test]
fn what_is_written_is_plain_c() {
    let a = text(PLAYER, "Player", &[ty(0x20, 8, "", "void (*)(int)", Over::Refuse), Op::Insert { at: 0x18, len: 3 }]);
    assert!(parse::c("Yours", &a, 8, &Types::default()).is_ok(), "{a}");
}
