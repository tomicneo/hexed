//! Finds the files a PDB names on this computer.
//!
//! The paths in a PDB are somebody else's text, and the programs looked at here can be hostile: just
//! opening `\\server\x` tells that server who is asking. So a path is judged by its letters first, and
//! links on the way to a file are read, not followed.
use super::{
    Checksum, SourceFile,
    ground::{self, Ground},
    text::{From, LARGEST, Text},
};
use crate::re::sym::debug::is_local;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Where a file is, with its text if it can be shown.
#[derive(Clone)]
pub enum Place {
    /// What the program was built from. Also when the PDB has no checksum, so nobody can tell.
    Right(Arc<Text>),
    /// Another version of it: lines may be off.
    Changed(Arc<Text>),
    Missing,
    /// Not on a drive of this computer, so only the user may open it.
    Refused,
    /// Why it cannot be shown, as a sentence.
    Unusable(String),
}

/// Where else to look. The user's answers are kept in the project.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Roots {
    /// The folders of the program and of its PDB.
    #[serde(skip)]
    pub beside: Vec<PathBuf>,
    /// Folders that the user has named to be searched: see `ground`.
    pub folders: Vec<PathBuf>,
    /// The start of a path in a PDB, and what stands for it here.
    pub moved: Vec<(String, PathBuf)>,
    /// The very files that the user has picked, by their paths in a PDB. Only these are opened wherever
    /// they lie, also on a share.
    pub picked: Vec<(String, PathBuf)>,
}

/// The parts of a path in either spelling.
fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect()
}

impl Roots {
    /// The user has shown where the file with this path in the PDB is. What the two paths do not have
    /// in common is used for all others.
    pub fn learn(&mut self, path: &str, picked: &Path) {
        self.picked.retain(|p| p.0 != path);
        self.picked.push((path.into(), picked.into()));
        let picked = picked.to_string_lossy();
        let (theirs, ours) = (parts(path), parts(&picked));
        let same = theirs.iter().rev().zip(ours.iter().rev()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        // Something has to be left on both sides, or it would be said of every path there is.
        let same = same.min(theirs.len().min(ours.len()).saturating_sub(1));
        let from = theirs[..theirs.len() - same].join("\\");
        // Keeps what the picked path starts with, such as `\\server`.
        let mut end = picked.trim_end_matches(['/', '\\']);
        for _ in 0..same {
            end = end.rfind(['/', '\\']).map_or(end, |i| end[..i].trim_end_matches(['/', '\\']));
        }
        self.moved.retain(|m| !m.0.eq_ignore_ascii_case(&from));
        self.moved.insert(0, (from, end.into()));
    }

    /// Where the file can be, going by its path, and how many of its parts speak for that.
    fn candidates(&self, file: &SourceFile, grounds: &[Arc<Ground>]) -> Vec<(PathBuf, usize)> {
        let theirs = parts(&file.path);
        let mut out = vec![];
        for (from, to) in &self.moved {
            let from = parts(from);
            if theirs.len() >= from.len() && theirs.iter().zip(&from).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
                // A path like `C:` alone would be the current folder of that drive.
                let mut to = PathBuf::from(format!("{}\\", to.display()).trim_end_matches('\\').to_string() + if theirs.len() > from.len() { "\\" } else { "" });
                to.extend(&theirs[from.len()..]);
                out.push((to, usize::MAX));
            }
        }
        out.push((PathBuf::from(&file.path), usize::MAX));
        // From the folder of the program upwards, as builds lie in a folder below their sources.
        let near = self.beside.iter().flat_map(|f| f.ancestors().take(5));
        for folder in near.chain(grounds.iter().map(|g| &*g.folder)) {
            // The name alone could be any `main.cpp`, unless a checksum settles it.
            let least = if file.checksums.is_empty() { 2 } else { 1 };
            for n in (least..=theirs.len().saturating_sub(1).min(8)).rev() {
                out.push((folder.join(theirs[theirs.len() - n..].join("\\")), n));
            }
        }
        out
    }
}

/// An ordinary path of a file, going only by its letters.
pub(super) fn ordinary(path: &Path) -> bool {
    let Some(text) = path.to_str() else { return false };
    let b = text.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') || text.len() > 1000 {
        return false;
    }
    let device = |stem: &str| {
        let s = stem.trim_end().to_ascii_uppercase();
        matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") || (s.starts_with("COM") || s.starts_with("LPT")) && s.chars().count() == 4 && s.chars().nth(3).is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
    };
    parts(&text[3..]).iter().all(|p| {
        // A colon names a stream of a file, and Windows drops dots and spaces at the end.
        !p.contains([':', '*', '?', '"', '<', '>', '|']) && !p.contains(|c: char| c.is_control()) && (*p == ".." || !p.ends_with(['.', ' '])) && !device(p.split('.').next().unwrap_or(p))
    })
}

/// What stands at a path, without going through it if it is a link.
enum Look {
    Folder,
    File(u64),
    Link(PathBuf),
    /// Its contents are somewhere else, such as a file that only lies in the cloud.
    Away,
}

/// The disk, or something that notes what is asked of it.
trait Disk {
    fn local(&self, path: &Path) -> bool;
    fn look(&self, path: &Path) -> io::Result<Look>;
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
}

struct Real;

/// FILE_ATTRIBUTE_RECALL_ON_OPEN and FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
#[cfg(windows)]
pub(super) const AWAY: u32 = 0x44_0000;

impl Disk for Real {
    fn local(&self, path: &Path) -> bool {
        is_local(path)
    }
    fn look(&self, path: &Path) -> io::Result<Look> {
        let m = fs::symlink_metadata(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & AWAY != 0 {
                return Ok(Look::Away);
            }
        }
        Ok(match m.file_type() {
            t if t.is_symlink() => Look::Link(fs::read_link(path)?),
            t if t.is_dir() => Look::Folder,
            t if t.is_file() => Look::File(m.len()),
            _ => Look::Away,
        })
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

enum Way {
    /// The file with all links resolved, and its size.
    File(PathBuf, u64),
    Missing,
    Refused,
}

/// Go to a file one folder at a time, so that a link is seen before anything goes through it.
fn walk(path: &Path, disk: &dyn Disk) -> Way {
    let mut path = path.to_path_buf();
    'again: for _ in 0..16 {
        if !ordinary(&path) || !disk.local(&path) {
            return Way::Refused;
        }
        let text = path.to_string_lossy().into_owned();
        let mut rest: Vec<&str> = vec![];
        for p in parts(&text[3..]) {
            if p == ".." {
                rest.pop();
            } else {
                rest.push(p);
            }
        }
        let mut here = PathBuf::from(format!("{}:\\", &text[..1]));
        for (i, p) in rest.iter().enumerate() {
            here.push(p);
            match disk.look(&here) {
                Err(_) => return Way::Missing,
                Ok(Look::Away) => return Way::Refused,
                Ok(Look::Folder) => {}
                Ok(Look::File(size)) if i + 1 == rest.len() => return Way::File(here, size),
                Ok(Look::File(_)) => return Way::Missing,
                Ok(Look::Link(to)) => {
                    let to = to.to_string_lossy().into_owned();
                    // A junction names its target in the kernel's way.
                    let drive = |t: &&str| t.as_bytes().get(1) == Some(&b':');
                    let to = to.strip_prefix(r"\\?\").or(to.strip_prefix(r"\??\")).filter(drive).unwrap_or(&to);
                    let from = here.parent().unwrap_or(&here);
                    let mut next = if to.starts_with(['\\', '/']) || drive(&to) { PathBuf::from(to) } else { from.join(to) };
                    next.extend(&rest[i + 1..]);
                    path = next;
                    continue 'again;
                }
            }
        }
        return Way::Missing;
    }
    Way::Missing
}

impl Checksum {
    fn fits(&self, bytes: &[u8]) -> bool {
        use sha2::Digest;
        match self {
            Self::None => true,
            Self::Md5(sum) => md5::Md5::digest(bytes)[..] == sum[..],
            Self::Sha1(sum) => sha1::Sha1::digest(bytes)[..] == sum[..],
            Self::Sha256(sum) => sha2::Sha256::digest(bytes)[..] == sum[..],
        }
    }
}

fn read(file: &SourceFile, path: &Path, size: u64, disk: &dyn Disk) -> Place {
    if size > LARGEST {
        return Place::Unusable("The file is larger than 32 MB, so it is not shown as text".into());
    }
    // The checksum is that of the very bytes that are shown.
    let bytes = match disk.read(path) {
        Ok(b) => b,
        Err(e) => return Place::Unusable(format!("The file cannot be read: {e}")),
    };
    let changed = !file.checksums.is_empty() && !file.checksums.iter().any(|c| c.fits(&bytes));
    match Text::decode(&bytes) {
        Ok(text) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = Arc::new(Text::new(name, From::File { path: path.into(), changed }, text));
            if changed { Place::Changed(text) } else { Place::Right(text) }
        }
        Err(e) => Place::Unusable(e),
    }
}

/// Where the file is on this computer. Reads the disk, so it is asked in a background job.
pub fn find(file: &SourceFile, roots: &Roots) -> Place {
    let picked = roots.picked.iter().find(|p| p.0 == file.path).map(|p| open(file, &p.1));
    match picked {
        Some(found @ (Place::Right(_) | Place::Changed(_))) => found,
        // It may be gone since then. If nothing else is found either, that is what there is to say.
        why => match find_on(file, roots, &ground::of(roots), &Real) {
            Place::Missing | Place::Refused if why.is_some() => why.unwrap(),
            found => found,
        },
    }
}

fn find_on(file: &SourceFile, roots: &Roots, grounds: &[Arc<Ground>], disk: &dyn Disk) -> Place {
    let mut best: Option<(usize, Place)> = None;
    let mut refused = false;
    let mut look = |path: &Path, parts: usize| {
        match walk(path, disk) {
            Way::File(path, size) => match read(file, &path, size, disk) {
                right @ Place::Right(_) => return Some(right),
                // Of versions that have changed, the one whose path says most.
                other => best = Some(best.take().filter(|b| b.0 >= parts).unwrap_or((parts, other))),
            },
            Way::Refused => refused = true,
            Way::Missing => {}
        }
        None
    };
    if let Some(right) = roots.candidates(file, grounds).iter().find_map(|(p, n)| look(p, *n)) {
        return right;
    }
    // One of another name above it has to have something in common besides its own.
    for path in grounds.iter().flat_map(|g| g.like(&file.path, 1)) {
        let same = ground::common(&file.path, &path);
        if let Some(found) = (same > 1 || !file.checksums.is_empty()).then(|| look(&path, same)).flatten() {
            return found;
        }
    }
    let best = best.filter(|b| b.0 > 1 || !matches!(b.1, Place::Changed(_)));
    // Many files are called like those of a runtime, so only the checksum counts.
    if !file.checksums.is_empty() {
        for path in ground::runtime(&file.path) {
            if let Way::File(path, size) = walk(&path, disk)
                && let right @ Place::Right(_) = read(file, &path, size, disk)
            {
                return right;
            }
        }
    }
    best.map(|b| b.1).unwrap_or(if refused { Place::Refused } else { Place::Missing })
}

/// The text of a file that lies on a drive of this computer, whether a program was made from it or not.
pub fn text(path: &Path) -> Place {
    let file = SourceFile { path: path.to_string_lossy().into_owned(), checksums: vec![] };
    match walk(path, &Real) {
        Way::File(path, size) => read(&file, &path, size, &Real),
        Way::Missing => Place::Missing,
        Way::Refused => Place::Refused,
    }
}

/// The file that the user picked for one in the PDB. This opens what it is told to.
fn open(file: &SourceFile, picked: &Path) -> Place {
    match fs::metadata(picked) {
        Ok(m) if m.is_file() => read(file, picked, m.len(), &Real),
        Ok(_) => Place::Unusable("This is not a file".into()),
        Err(e) => Place::Unusable(format!("The file cannot be read: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    /// Notes everything that is asked of it.
    #[derive(Default)]
    struct Fake {
        files: HashMap<String, Vec<u8>>,
        links: HashMap<String, String>,
        asked: RefCell<Vec<String>>,
    }

    impl Disk for Fake {
        fn local(&self, path: &Path) -> bool {
            // Z: stands for a share.
            !path.to_string_lossy().to_lowercase().starts_with("z:")
        }
        fn look(&self, path: &Path) -> io::Result<Look> {
            let p = path.to_string_lossy().to_lowercase();
            self.asked.borrow_mut().push(p.clone());
            if let Some(to) = self.links.get(&p) {
                return Ok(Look::Link(to.into()));
            }
            if let Some(f) = self.files.get(&p) {
                return Ok(Look::File(f.len() as u64));
            }
            if self.files.keys().chain(self.links.keys()).any(|f| f.starts_with(&format!("{p}\\"))) { Ok(Look::Folder) } else { Err(io::ErrorKind::NotFound.into()) }
        }
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            let p = path.to_string_lossy().to_lowercase();
            self.asked.borrow_mut().push(p.clone());
            self.files.get(&p).cloned().ok_or(io::ErrorKind::NotFound.into())
        }
    }

    fn named(path: &str) -> SourceFile {
        SourceFile { path: path.into(), checksums: vec![] }
    }

    #[test]
    fn hostile_paths_open_nothing() {
        for path in [
            r"\\server\share\x.c", "//server/share/x.c", r"\/server\share\x.c", r"\\?\UNC\server\share\x.c", r"\\?\C:\x.c", r"\\.\pipe\x", r"\\.\PhysicalDrive0", r"\??\C:\x.c", r"\Device\Mup\server\x.c",
            r"C:x.c", r"C:\src\x.c:stream", r"C:\src\x.c::$DATA", r"C:\src\NUL", r"C:\src\nul.c", r"C:\src\com1.txt", r"C:\src\COM¹", r"C:\src\CON .c", r"C:\src\x.c.", r"C:\src\x.c ", r"C:\src\a*.c", "C:\\src\\\u{1}.c",
            r"Z:\share\x.c", r"z:/share/x.c", "x.c", r"src\x.c", "", "C:", r"C:\", "http://server/x.c", "file://server/x.c", r"\x.c", "/rustc/0123/library/core/src/hint.rs",
        ] {
            let disk = Fake::default();
            assert!(matches!(find_on(&named(path), &Roots::default(), &[], &disk), Place::Refused), "{path}");
            assert!(disk.asked.borrow().is_empty(), "{path}: {:?}", disk.asked);
        }
    }

    #[test]
    fn links_are_read_and_not_followed() {
        for to in [r"\\server\share", r"\\?\UNC\server\share", r"\??\UNC\server\share", r"Z:\share", r"\\.\pipe", r"\Device\Mup\server"] {
            let mut disk = Fake::default();
            disk.links.insert(r"c:\src\lib".into(), to.into());
            assert!(matches!(find_on(&named(r"C:\src\lib\x.c"), &Roots::default(), &[], &disk), Place::Refused), "{to}");
            assert_eq!(*disk.asked.borrow(), [r"c:\src", r"c:\src\lib"], "{to}");
        }
        let mut disk = Fake::default();
        disk.links.insert(r"c:\src\lib".into(), r"\??\D:\real".into());
        disk.links.insert(r"d:\real\y".into(), r"..\other".into());
        disk.links.insert(r"c:\round".into(), r"C:\round".into());
        disk.files.insert(r"d:\other\x.c".into(), b"int x;".to_vec());
        match find_on(&named(r"C:\src\lib\y\x.c"), &Roots::default(), &[], &disk) {
            Place::Right(t) => assert_eq!(t.from, From::File { path: r"D:\other\x.c".into(), changed: false }),
            _ => panic!("the link leads to a file of this computer"),
        }
        assert!(matches!(find_on(&named(r"C:\round\x.c"), &Roots::default(), &[], &disk), Place::Missing));
    }

    #[test]
    fn one_answer_is_enough_for_all_files() {
        let mut disk = Fake::default();
        disk.files.insert(r"d:\work\game\src\deep\a.cpp".into(), b"int a;".to_vec());
        disk.files.insert(r"d:\work\game\src\b.cpp".into(), b"int b;".to_vec());
        let mut roots = Roots::default();
        assert!(matches!(find_on(&named(r"E:\Build\7\src\b.cpp"), &roots, &[], &disk), Place::Missing));
        roots.learn(r"E:\Build\7\src\deep\a.cpp", Path::new(r"D:\work\game\SRC\deep\a.cpp"));
        assert_eq!(roots.moved, [(r"E:\Build\7".to_string(), PathBuf::from(r"D:\work\game"))]);
        assert!(matches!(find_on(&named("e:/build/7/src/b.cpp"), &roots, &[], &disk), Place::Right(_)));
        // Not that of a folder which only starts with the same letters.
        assert!(matches!(find_on(&named(r"E:\Build\77\src\b.cpp"), &roots, &[], &disk), Place::Missing));
        // A path from another computer that would be refused here is fine once it leads somewhere else.
        roots.learn(r"\\build\drop\src\b.cpp", Path::new(r"D:\work\game\src\b.cpp"));
        assert!(matches!(find_on(&named(r"\\build\drop\src\deep\a.cpp"), &roots, &[], &disk), Place::Right(_)));
        // One picked on a share does not make others there open by themselves.
        roots.learn(r"X:\y\src\b.cpp", Path::new(r"\\server\y\src\b.cpp"));
        assert_eq!(roots.moved[0], ("X:".to_string(), PathBuf::from(r"\\server")));
        disk.asked.borrow_mut().clear();
        find_on(&named(r"X:\y\src\deep\a.cpp"), &roots, &[], &disk);
        assert!(disk.asked.borrow().iter().all(|a| !a.contains("server")), "{:?}", disk.asked);
        // The whole path is the same but for the drive.
        roots.learn(r"C:\src\b.cpp", Path::new(r"D:\src\b.cpp"));
        assert_eq!(roots.moved[0], ("C:".to_string(), PathBuf::from("D:")));
        disk.files.insert(r"d:\src\c.cpp".into(), b"int c;".to_vec());
        assert!(matches!(find_on(&named(r"C:\src\c.cpp"), &roots, &[], &disk), Place::Right(_)));
    }

    #[test]
    fn beside_the_program_the_checksum_decides() {
        use sha2::Digest;
        let mut disk = Fake::default();
        disk.files.insert(r"d:\game\main.cpp".into(), b"int right;".to_vec());
        disk.files.insert(r"d:\game\src\main.cpp".into(), b"int wrong;".to_vec());
        let roots = Roots { beside: vec![r"D:\game\x64\Release".into()], ..Default::default() };
        let mut file = named(r"E:\agent\src\main.cpp");
        let name = |p: &Place| match p {
            Place::Right(t) | Place::Changed(t) => (t.all().to_string(), matches!(p, Place::Right(_))),
            _ => panic!("nothing is found"),
        };
        // Without a checksum the folders have to agree.
        assert_eq!(name(&find_on(&file, &roots, &[], &disk)), ("int wrong;".into(), true));
        file.checksums = vec![Checksum::Sha256(sha2::Sha256::digest(b"int right;").into())];
        assert_eq!(name(&find_on(&file, &roots, &[], &disk)), ("int right;".into(), true));
        file.checksums = vec![Checksum::Md5(md5::Md5::digest(b"int other;").into())];
        assert_eq!(name(&find_on(&file, &roots, &[], &disk)), ("int wrong;".into(), false));
        // Parts that were not built again have the checksum of the version before.
        file.checksums.push(Checksum::Sha256(sha2::Sha256::digest(b"int right;").into()));
        assert_eq!(name(&find_on(&file, &roots, &[], &disk)), ("int right;".into(), true));
        assert!(Checksum::Sha1(sha1::Sha1::digest(b"x").into()).fits(b"x") && !Checksum::Sha1([0; 20]).fits(b"x"));
    }

    #[test]
    fn what_is_not_text_is_said_so() {
        let mut disk = Fake::default();
        disk.files.insert(r"c:\a.c".into(), b"MZ\0\0".to_vec());
        assert!(matches!(find_on(&named(r"C:\a.c"), &Roots::default(), &[], &disk), Place::Unusable(e) if e.contains("not text")));
        disk.asked.borrow_mut().clear();
        disk.files.insert(r"c:\b.c".into(), vec![b' '; LARGEST as usize + 1]);
        assert!(matches!(find_on(&named(r"C:\b.c"), &Roots::default(), &[], &disk), Place::Unusable(e) if e.contains("32 MB")));
        assert_eq!(disk.asked.borrow().len(), 1, "it is not read");
    }
}
