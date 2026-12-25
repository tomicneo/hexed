//! The folders of the user in which sources are looked for, what lies in them, and whose code a file is.
//!
//! A program or its PDB never makes a folder a ground. The names in a PDB only choose among the files
//! that lie in one, and a checksum has the last word. All of this reads the disk, so jobs ask it.
use super::find::{Roots, ordinary};
use crate::re::sym::debug::is_local;
use std::{
    cmp::Reverse,
    collections::HashMap,
    fs::{self, DirEntry},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

/// How much is read of one ground.
const NAMES: usize = 200_000;
const DEPTH: usize = 24;
const LONGEST: Duration = Duration::from_secs(2);
/// A list older than this is made again for a name that it does not have.
const OLD: Duration = Duration::from_secs(30);
/// Nobody's sources, and a lot of files.
const SKIPPED: [&str; 5] = [".git", ".hg", ".svn", ".vs", "node_modules"];

/// A folder that is searched.
pub struct Ground {
    pub folder: PathBuf,
    list: Mutex<Option<(Instant, Arc<List>)>>,
}

/// The names of all files in a ground, without regard to case.
#[derive(Default)]
struct List {
    folders: Vec<PathBuf>,
    files: Vec<(Box<str>, u32)>,
}

impl List {
    fn new(root: &Path) -> Self {
        let begun = Instant::now();
        let mut list = Self::default();
        // Folder by folder, so that what lies near the top is there if there is too much of it.
        let mut level = vec![root.to_path_buf()];
        for _ in 0..DEPTH {
            for folder in std::mem::take(&mut level) {
                if list.files.len() >= NAMES || begun.elapsed() > LONGEST {
                    break;
                }
                let at = list.folders.len() as u32;
                for entry in fs::read_dir(&folder).into_iter().flatten().flatten().take(NAMES - list.files.len()) {
                    let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
                    match here(&entry) {
                        Some(true) if !SKIPPED.iter().any(|s| name.eq_ignore_ascii_case(s)) => level.push(entry.path()),
                        Some(false) => list.files.push((name.into(), at)),
                        _ => {}
                    }
                }
                list.folders.push(folder);
            }
        }
        list.files.sort_by_cached_key(|f| f.0.to_lowercase());
        list
    }

    fn named(&self, name: &str) -> Vec<PathBuf> {
        let name = name.to_lowercase();
        let first = self.files.partition_point(|f| f.0.to_lowercase() < name);
        self.files[first..].iter().take_while(|f| f.0.to_lowercase() == name).map(|(n, at)| self.folders[*at as usize].join(&**n)).collect()
    }
}

/// Whether an entry is a folder or a file. `None` for links and what lies in the cloud, which are left
/// alone. All of it is known from the folder, so nothing is opened for it.
fn here(entry: &DirEntry) -> Option<bool> {
    let kind = entry.file_type().ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if entry.metadata().ok()?.file_attributes() & super::find::AWAY != 0 {
            return None;
        }
    }
    match (kind.is_symlink(), kind.is_dir(), kind.is_file()) {
        (false, true, _) => Some(true),
        (false, _, true) => Some(false),
        _ => None,
    }
}

impl Ground {
    fn new(folder: PathBuf) -> Self {
        Self { folder, list: Mutex::default() }
    }

    /// The files of this name, wherever they lie in it.
    pub fn named(&self, name: &str) -> Vec<PathBuf> {
        // Whoever else asks meanwhile waits for the same list.
        let mut kept = self.list.lock().unwrap();
        if let Some((made, list)) = &*kept {
            let found = list.named(name);
            // Folders are also moved and given other names meanwhile.
            let there = found.iter().take(100).any(|f| f.is_file());
            if there || found.is_empty() && made.elapsed() < OLD {
                return found;
            }
        }
        let list = Arc::new(List::new(&self.folder));
        let found = list.named(name);
        *kept = Some((Instant::now(), list));
        found
    }

    /// All files with one of these ends, such as `.dll`, those near the top first.
    pub fn ending(&self, ends: &[&str]) -> Vec<PathBuf> {
        self.named("");
        let kept = self.list.lock().unwrap();
        let Some((_, list)) = &*kept else { return vec![] };
        let mut found: Vec<_> = list.files.iter().filter(|f| ending(&f.0, ends)).collect();
        found.sort_by_key(|f| f.1);
        found.into_iter().map(|(n, at)| list.folders[*at as usize].join(&**n)).collect()
    }

    /// The files that a path from somewhere else can mean, those that have more of it in common first.
    /// `least` is how many of its parts that has to be.
    pub fn like(&self, path: &str, least: usize) -> Vec<PathBuf> {
        let mut found: Vec<_> = self.named(path.rsplit(['/', '\\']).next().unwrap_or(path)).into_iter().map(|p| (common(path, &p), p)).filter(|f| f.0 >= least).collect();
        found.sort_by_key(|f| Reverse(f.0));
        // Reading a file for its checksum takes longer than finding it.
        found.truncate(100);
        found.into_iter().map(|f| f.1).collect()
    }
}

fn ending(name: &str, ends: &[&str]) -> bool {
    ends.iter().any(|e| name.len() > e.len() && name.is_char_boundary(name.len() - e.len()) && name[name.len() - e.len()..].eq_ignore_ascii_case(e))
}

/// The files directly in a folder with one of these ends, whether it is in a ground or not.
pub fn beside(folder: &Path, ends: &[&str]) -> Vec<PathBuf> {
    let entries = Some(folder).filter(|f| is_local(f)).into_iter().flat_map(fs::read_dir).flatten().flatten().take(10_000);
    entries.filter(|e| e.file_name().to_str().is_some_and(|n| ending(n, ends)) && here(e) == Some(false)).map(|e| e.path()).collect()
}

/// How many parts at their ends two paths have in common.
pub(super) fn common(path: &str, other: &Path) -> usize {
    let other = other.to_string_lossy();
    path.rsplit(['/', '\\']).zip(other.rsplit(['/', '\\'])).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()
}

/// What was found out about the disk, once for all programs.
#[derive(Default)]
struct Known {
    grounds: Vec<Arc<Ground>>,
    /// The project around a folder.
    projects: HashMap<PathBuf, Option<PathBuf>>,
    /// The folder that hexed was started in.
    started: Option<PathBuf>,
    /// Where the texts of the runtimes are: of C++, and of Rust.
    runtimes: Option<[Vec<PathBuf>; 2]>,
}

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

fn ground(folder: &Path) -> Arc<Ground> {
    let all = &mut KNOWN.lock().unwrap().grounds;
    if let Some(g) = all.iter().find(|g| g.folder == folder) {
        return g.clone();
    }
    all.push(Arc::new(Ground::new(folder.into())));
    all.last().unwrap().clone()
}

/// Remember the folder that hexed was started in: programs that lie in it have their sources there.
pub fn started(folder: PathBuf) {
    KNOWN.lock().unwrap().started = Some(folder);
}

/// Whether sources can be looked for in this folder. A whole drive, the folder of the user and those of
/// Windows are no projects, and a share would learn who is asking.
pub fn allowed(folder: &Path) -> bool {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    folder.parent().is_some()
        && ordinary(folder)
        && is_local(folder)
        && !var("SystemRoot").is_some_and(|w| within(folder, &w))
        && !["USERPROFILE", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"].iter().filter_map(|n| var(n)).any(|f| within(&f, folder))
}

/// Whether `path` is `folder` or lies in it, without regard to case.
fn within(path: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(folder))
}

/// The root of the project that a folder is in: the outermost folder with a project, up to the first
/// repository.
fn project(of: &Path) -> Option<PathBuf> {
    let mut found = None;
    for folder in of.ancestors().take_while(|f| allowed(f)) {
        let names = || fs::read_dir(folder).into_iter().flatten().flatten().take(10_000).filter_map(|e| Some(e.file_name().to_str()?.to_ascii_lowercase()));
        if names().any(|n| [".git", ".hg", ".svn"].contains(&&*n)) {
            return Some(folder.into());
        }
        if names().any(|n| matches!(&*n, "cmakelists.txt" | "cargo.toml") || n.ends_with(".sln") || n.ends_with(".slnx")) {
            found = Some(folder.to_path_buf());
        }
    }
    found
}

/// The grounds of a program: the folders that the user has named, the one hexed was started in if the
/// program lies there, and the project that it is in.
pub fn of(roots: &Roots) -> Vec<Arc<Ground>> {
    let started = KNOWN.lock().unwrap().started.clone();
    let mut folders: Vec<PathBuf> = roots.folders.iter().filter(|f| allowed(f)).cloned().collect();
    folders.extend(started.filter(|s| allowed(s) && roots.beside.iter().any(|b| within(b, s))));
    for folder in &roots.beside {
        let known = KNOWN.lock().unwrap().projects.get(folder).cloned();
        folders.extend(known.unwrap_or_else(|| {
            let found = project(folder);
            KNOWN.lock().unwrap().projects.insert(folder.clone(), found.clone());
            found
        }));
    }
    let mut out: Vec<PathBuf> = vec![];
    // One inside of another would only be read twice.
    folders.sort_by_key(|f| f.as_os_str().len());
    for f in folders {
        if !out.iter().any(|o| within(&f, o)) {
            out.push(f);
        }
    }
    out.iter().map(|f| ground(f)).collect()
}

// ---------------------------------------------------------------- Whose code

/// Whose code a file is that is not the user's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Whose {
    Cpp,
    Rust,
    Windows,
    Package,
}

impl Whose {
    /// After "This is code of".
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpp => "the C++ runtime",
            Self::Rust => "Rust's own library",
            Self::Windows => "Windows",
            Self::Package => "a package",
        }
    }
}

/// `None` for the user's own code. Goes by the letters of the path alone, so it says the same wherever a
/// program was built.
pub fn whose(path: &str) -> Option<Whose> {
    const PLACES: [(&str, Whose); 17] = [
        (r"\vctools\", Whose::Cpp),
        (r"\vc\tools\msvc\", Whose::Cpp),
        (r"\vc\tools\llvm\", Whose::Cpp),
        (r"\vc\auxiliary\", Whose::Cpp),
        (r"\minkernel\crts\", Whose::Cpp),
        (r"\crt_bld\", Whose::Cpp),
        (r"\windows kits\10\source\", Whose::Cpp),
        (r"\rustc\", Whose::Rust),
        (r"\rustlib\src\", Whose::Rust),
        (r"\rust\deps\", Whose::Rust),
        (r"\windows kits\", Whose::Windows),
        (r"\minkernel\", Whose::Windows),
        (r"\onecore\", Whose::Windows),
        (r"\.cargo\", Whose::Package),
        (r"\registry\src\index.crates.io-", Whose::Package),
        (r"\vcpkg_installed\", Whose::Package),
        (r"\node_modules\", Whose::Package),
    ];
    // Some paths begin inside of such a folder.
    let path = format!("\\{}", path.replace('/', "\\").to_ascii_lowercase());
    PLACES.iter().find(|p| path.contains(p.0)).map(|p| p.1)
}

/// Where the text of somebody else's file can be, by its name. Only a checksum tells the right one.
pub(super) fn runtime(path: &str) -> Vec<PathBuf> {
    let which = match whose(path) {
        Some(Whose::Cpp) => 0,
        Some(Whose::Rust) => 1,
        _ => return vec![],
    };
    let known = KNOWN.lock().unwrap().runtimes.clone();
    let all = known.unwrap_or_else(|| {
        let found = runtimes();
        KNOWN.lock().unwrap().runtimes = Some(found.clone());
        found
    });
    all[which].iter().flat_map(|f| ground(f).like(path, 1)).collect()
}

fn runtimes() -> [Vec<PathBuf>; 2] {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    // `*` stands for any one folder.
    let each = |start: Option<PathBuf>, way: &str| {
        let mut at: Vec<PathBuf> = start.into_iter().filter(|s| is_local(s)).collect();
        for part in way.split('/') {
            at = match part {
                "*" => at.iter().flat_map(|f| fs::read_dir(f).into_iter().flatten().flatten()).filter(|e| here(e) == Some(true)).map(|e| e.path()).collect(),
                name => at.iter().map(|f| f.join(name)).filter(|f| fs::symlink_metadata(f).is_ok_and(|m| m.is_dir())).collect(),
            };
        }
        at
    };
    let mut cpp = vec![];
    for start in ["ProgramFiles", "ProgramFiles(x86)"] {
        cpp.extend(each(var(start), "Microsoft Visual Studio/*/*/VC/Tools/MSVC/*/crt/src"));
        cpp.extend(each(var(start), "Microsoft Visual Studio/*/*/VC/Tools/MSVC/*/include"));
        cpp.extend(each(var(start), "Windows Kits/10/Source/*/ucrt"));
    }
    let rustup = var("RUSTUP_HOME").or_else(|| Some(var("USERPROFILE")?.join(".rustup")));
    [cpp, each(rustup, "toolchains/*/lib/rustlib/src/rust/library")]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hexed-ground-{}-{name}", std::process::id()));
        fs::remove_dir_all(&d).ok();
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(path: PathBuf) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }

    #[test]
    fn a_project_is_the_outermost_up_to_the_first_repository() {
        let d = folder("project");
        put(d.join("CMakeLists.txt"));
        put(d.join("repo/.git/HEAD"));
        put(d.join("repo/game/Cargo.toml"));
        put(d.join("repo/game/crates/one/Cargo.toml"));
        put(d.join("repo/game/target/debug/one.exe"));
        let at = d.join("repo/game/target/debug");
        assert_eq!(project(&at), Some(d.join("repo")));
        fs::remove_dir_all(d.join("repo/.git")).unwrap();
        assert_eq!(project(&at), Some(d.clone()));
        fs::remove_file(d.join("CMakeLists.txt")).unwrap();
        put(d.join("repo/All.SLN"));
        assert_eq!(project(&at), Some(d.join("repo")));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn everything_in_a_ground_is_found_but_not_what_lies_behind_links() {
        let d = folder("list");
        put(d.join("src/deep/er/Text.cpp"));
        put(d.join("tools/text.CPP"));
        put(d.join(".git/text.cpp"));
        put(d.join("web/node_modules/text.cpp"));
        #[cfg(windows)]
        {
            // One that leads back to the start. A junction needs no rights, unlike a symbolic link.
            use std::os::windows::process::CommandExt;
            let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(d.join("round")).arg(&d).creation_flags(0x0800_0000).output().unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        let g = Ground::new(d.clone());
        let mut found = g.named("text.cpp");
        found.sort();
        assert_eq!(found, [d.join("src/deep/er").join("Text.cpp"), d.join("tools").join("text.CPP")]);
        assert_eq!(g.like(r"E:\agent\tools\text.cpp", 2), [d.join("tools").join("text.CPP")]);
        assert_eq!(g.like(r"E:\agent\deep\er\text.cpp", 1)[0], d.join("src/deep/er").join("Text.cpp"));
        assert!(g.named("other.cpp").is_empty());
        // What is there twice is read once.
        let roots = Roots { folders: vec![d.join("src"), d.clone()], ..Default::default() };
        assert_eq!(of(&roots).iter().map(|g| &g.folder).collect::<Vec<_>>(), [&d]);
        fs::remove_dir_all(d).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn whole_drives_and_what_belongs_to_windows_are_no_grounds() {
        let user = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        for no in [Path::new(r"C:\"), &user, user.parent().unwrap(), &windows, &windows.join("System32"), Path::new(r"C:\Program Files"), Path::new(r"\\server\share\src"), Path::new("src"), Path::new("")] {
            assert!(!allowed(no), "{}", no.display());
        }
        assert!(allowed(&user.join("work")) && allowed(Path::new(r"D:\work")));
    }

    #[test]
    fn whose_a_file_is() {
        for own in [r"E:\agent\src\main.cpp", "/home/me/crab/src/main.rs", r"C:\work\crt\startup.c", ""] {
            assert_eq!(whose(own), None, "{own}");
        }
        for (path, of) in [
            (r"D:\a\_work\1\s\src\vctools\crt\vcstartup\src\startup\exe_main.cpp", Whose::Cpp),
            (r"C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC\14.40.33807\include\xstring", Whose::Cpp),
            (r"minkernel\crts\ucrt\src\appcrt\heap\malloc.cpp", Whose::Cpp),
            (r"D:\os\src\minkernel\crts\ucrt\src\appcrt\heap\malloc.cpp", Whose::Cpp),
            (r"C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\um\winnt.h", Whose::Windows),
            (r"/rustc/0123456789abcdef\library\core\src\hint.rs", Whose::Rust),
            (r"C:\Users\me\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\sha2-0.10\src\lib.rs", Whose::Package),
        ] {
            assert_eq!(whose(path), Some(of), "{path}");
        }
    }
}
