//! What is shown for a type, and what names in a text lead to.
use super::*;
use hexed::re::source::meant;
use std::sync::LazyLock;

/// `source_types.cpp`, built from a copy that is gone afterwards if `gone`.
fn built(what: &'static str, bits: u32, gone: bool) -> Option<(Lines, Types)> {
    let path = made(what, &["source_types.cpp"], || {
        let mut c = cl(bits)?;
        c.args(["/Od", "/Zi", "/EHsc", "/std:c++20", &format!("/Fe:{what}.exe")]);
        if gone {
            let copy = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{what}.cpp"));
            fs::copy(fixtures().join("source_types.cpp"), &copy).unwrap();
            c.arg(copy);
        } else {
            c.arg(fixtures().join("source_types.cpp"));
        }
        Some(c)
    })?;
    let _ = fs::remove_file(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{what}.cpp")));
    let (image, snap, lines) = open(&path);
    let loaded = debug::load(&snap, &image, Some(&path), &Options::default(), &Token::default());
    Some((lines, Types { libs: vec![loaded.types.unwrap(), win32::lib(bits as u8 / 8)] }))
}

static HERE: LazyLock<(Lines, Types)> = LazyLock::new(|| built("types64", 64, false).expect("the x64 compiler"));
static SDK: LazyLock<Headers> = LazyLock::new(Headers::here);

/// The place of a field in the text and in the type.
fn places(d: &Definition) -> Vec<(&str, u32)> {
    d.fields.iter().map(|f| (f.path.as_str(), f.offset)).collect()
}

/// The text of the lines that something is on.
fn dim(d: &Definition) -> Vec<&str> {
    d.idle.iter().map(|s| &d.text.line(s.line)[s.cols.start as usize..s.cols.end as usize]).collect()
}

#[test]
fn classes_are_shown_as_people_write_them() {
    let (lines, types) = &*HERE;
    let show = |name: &str| {
        let d = definition(types, name, "", Some(lines), &Roots::default(), &Headers::default()).unwrap_or_else(|| panic!("{name}"));
        assert!(matches!(&d.text.from, From::File { changed: false, .. }), "{name} is {:?}", d.text.from);
        for f in &d.fields {
            assert_eq!(&d.text.line(f.at.line)[f.at.cols.start as usize..f.at.cols.end as usize], last(&f.path), "{name}");
        }
        d
    };
    // Values behind a name in braces, a constructor that sets members, functions with a body.
    let d = show("game::Entity");
    assert_eq!(places(&d), [("id_", 8), ("health", 12), ("armor", 16), ("speed", 20), ("turn", 24), ("position", 28), ("name", 40), ("path", 72), ("marks", 96), ("on_hit", 112), ("refs", 176)]);
    assert!(dim(&d).is_empty());
    // Members of a type inside that has a name belong to that type.
    let d = show("game::Player");
    let names: Vec<&str> = places(&d).iter().map(|p| p.0).collect();
    assert_eq!(names, ["state", "slots", "gold", "silver", "money", "any.i", "any.f", "any", "next", "previous", "callback", "grid", "matrix", "always"]);
    assert_eq!(dim(&d), ["never"]);
    assert_eq!(places(&show("game::Player::Slot")), [("item", 0), ("amount", 2), ("flags", 2), ("kind", 3)]);
    assert_eq!(places(&show("game::Pool<game::Vec3, 4>")), [("items", 0), ("used", 48), ("more", 56)]);
    assert_eq!(places(&show("game::Size")), [("width", 0), ("height", 4)]);
    // A PDB names no place for these.
    let d = show("game::Player::State");
    assert!(d.text.line(d.at.line).contains("enum State { Idle, Running = 5 }"));
    let d = show("game::Player::Slot::Kind");
    assert!(d.text.line(d.at.line).contains("enum class Kind"));
}

/// A type of the program that has a name and a size in common with one of Windows.
#[test]
fn a_type_of_the_program_is_not_shown_as_one_of_windows() {
    let (gone, wide) = built("elsewhere64", 64, true).unwrap();
    let mut all = vec![(Some(&gone), &wide), (None, &wide)];
    let narrow = built("elsewhere32", 32, true);
    all.extend(narrow.iter().flat_map(|n| [(Some(&n.0), &n.1), (None, &n.1)]));
    for (lines, types) in all {
        for (name, fields) in [("RECT", &["x", "y", "w", "h"][..]), ("POINT", &["yaw", "pitch"]), ("LIST_ENTRY", &["owner", "title"]), ("SYSTEMTIME", &["hp", "mp", "str_", "dex", "wis", "luck", "level", "zone"])] {
            let d = definition(types, name, "", lines, &Roots::default(), &SDK).unwrap();
            assert_eq!((&d.text.from, places(&d).iter().map(|p| p.0).collect::<Vec<_>>()), (&From::Written, fields.to_vec()), "{name}");
        }
        // Even if nothing tells them apart but the file that the PDB names.
        if lines.is_some() {
            let d = definition(types, "SIZE", "", lines, &Roots::default(), &SDK).unwrap();
            assert_eq!(d.text.from, From::Written);
        }
    }
}

/// A type that a program got from a header of Windows is shown from there also through its PDB.
#[test]
fn a_windows_type_in_a_pdb_is_shown_from_its_header() {
    if SDK.is_empty() {
        return eprintln!("NOT TESTED: headers, because no Windows SDK is installed");
    }
    let b = ALL.iter().find(|b| b.what == "slow64").unwrap();
    let types = Types { libs: b.types.libs.iter().cloned().chain([win32::lib(8)]).collect() };
    let of = |name: &str| definition(&types, name, "", Some(&b.lines), &Roots::default(), &SDK).unwrap();
    let mut seen = 0;
    for name in ["_LIST_ENTRY", "_RTL_CRITICAL_SECTION", "_STARTUPINFOW", "_OVERLAPPED", "_EXCEPTION_RECORD"] {
        if b.types.get(name).is_some() {
            let d = of(name);
            println!("{name}: {:?} line {}", d.text.from, d.at.line);
            assert!(d.text.from != From::Written, "{name}");
            seen += 1;
        }
    }
    assert!(seen >= 4, "{seen}");
}

/// Of the many copies of a structure in the headers, that one which everybody knows.
#[test]
fn headers_are_chosen_like_people_do() {
    if SDK.is_empty() {
        return eprintln!("NOT TESTED: headers, because no Windows SDK is installed");
    }
    for ptr in [8, 4] {
        let types = Types { libs: vec![win32::lib(ptr)] };
        for (name, header) in [("LUID", "winnt.h"), ("FILETIME", "minwindef.h"), ("OVERLAPPED", "minwinbase.h"), ("UNICODE_STRING", "winternl.h"), ("LOGFONTW", "wingdi.h"), ("RECTL", "windef.h"), ("BITMAPINFOHEADER", "wingdi.h"), ("DECIMAL", "wtypes.h"), ("NMHDR", "winuser.h"), ("MDL", "wdm.h"), ("CONTEXT", "winnt.h")] {
            // The headers for drivers are installed by themselves.
            let Ok(d) = SDK.definition(&types, name) else { assert_eq!(name, "MDL"); continue };
            assert_eq!(d.text.name.to_ascii_lowercase(), header, "{name}");
        }
        // Not the copy for the compiler of interfaces, which is the first in some headers.
        let d = SDK.definition(&types, "OVERLAPPED").unwrap();
        let before = (d.lines.start.saturating_sub(3)..d.lines.start).map(|l| d.text.line(l)).collect::<String>();
        assert!(!before.contains("MIDL"), "{before}");
    }
}

/// A folder like that of an SDK, with one header.
fn kit(name: &str, header: &str) -> (Headers, PathBuf) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("kit-{name}-{}", std::process::id()));
    let file = root.join(r"10.0.1.0\um\a.h");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, header).unwrap();
    (Headers::in_folder(&root), file)
}

#[test]
fn a_header_that_changes_is_not_read_at_the_old_places() {
    let source = "struct Second { int c; int d; };\nstruct Plain { int a; int b; };\n";
    let known = Types { libs: vec![win32::lib(8)] };
    let types = Types { libs: vec![Arc::new(parse::c("Yours", source, 8, &known).unwrap()), win32::lib(8)] };
    for other in ["\u{e9}".repeat(200), "x".into(), source.replace("int a", "int\u{e9}")] {
        let (headers, file) = kit("changing", source);
        // This makes the index and reads no text.
        assert_eq!(headers.definition(&types, "IMAGE_FILE_HEADER").err(), Some(Why::Missing));
        fs::write(&file, other).unwrap();
        // The clock of files does not tell two moments apart that are too close.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(1);
        fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        for name in ["Second", "Plain"] {
            let got = headers.definition(&types, name).map(|d| d.lines);
            assert!(matches!(got, Err(Why::Differs(_))), "{name}: {got:?}");
        }
        fs::remove_dir_all(file.ancestors().nth(3).unwrap()).unwrap();
    }
}

/// F12 on a name as it stands in the text of some function.
#[test]
fn a_short_name_leads_to_the_type_it_means() {
    let types = &HERE.1;
    let of = |around: &str, name: &str| meant(types, around, name).map(|d| d.name.to_string());
    for (around, name, full) in [
        ("game::Player::hit", "State", "game::Player::State"),
        ("game::Player::hit", "Slot", "game::Player::Slot"),
        ("game::Player::hit", "Vec3", "game::Vec3"),
        ("game::Player::Slot", "Kind", "game::Player::Slot::Kind"),
        ("main", "game::Player", "game::Player"),
        ("game::Player", "Player::Slot", "game::Player::Slot"),
        ("game::Pool<game::Vec3, 4>::add", "Pool", "game::Pool<game::Vec3, 4>"),
        ("main", "RECT", "RECT"),
        ("main", "Slot", "Slot"),
        // There is only one of that name.
        ("main", "Any", "game::Player::Any"),
    ] {
        assert_eq!(of(around, name).as_deref(), Some(full), "{name} in {around}");
    }
    assert_eq!(of("main", "NotAType"), None);
}
