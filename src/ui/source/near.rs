//! Lines of modules that are not open: libraries and programs that lie in the grounds of one that is.
use super::known::{self, Of, Pdb};
use crate::{
    core::{buffer::Buffer, jobs::Token},
    re::{
        image,
        source::{FileId, Lines, Roots, ground},
        sym::{self, DebugState, Options},
    },
    ui::app::App,
};
use std::{
    cmp::Reverse,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

/// How many modules are looked at for one question, and how long that may take.
const MOST: usize = 64;
const LONGEST: Duration = Duration::from_secs(5);

/// When a file was written, and how long it is.
pub(super) type Stamp = (SystemTime, u64);

pub(super) fn stamp(path: &Path) -> Option<Stamp> {
    std::fs::metadata(path).and_then(|m| Ok((m.modified()?, m.len()))).ok()
}

/// Open a file with its PDB, as if it was a document of its own.
pub(super) fn open(path: &Path, options: &Options, roots: Roots, token: &Token) -> Option<Of> {
    let snap = Buffer::open(path).ok()?.snapshot();
    let image = Arc::new(image::parse(&snap.all())?);
    if options.chosen.is_none() {
        sym::debug::wanted(&snap, &image)?;
    }
    let debug = sym::debug::load(&snap, &image, Some(path), options, token);
    let DebugState::Loaded { from, .. } = debug.state else { return None };
    let lines = Lines::open(&from, &snap, &image, token).ok()?;
    let mut pdb = Pdb::new(Arc::new(lines), known::beside(Some(path), &from, roots));
    pdb.types = debug.types;
    Some(Of { name: path.file_name()?.to_string_lossy().into_owned(), base: 0, size: u64::MAX, pdb: Arc::new(pdb) })
}

#[derive(Default)]
pub(super) struct Near {
    /// Modules that were looked at, with the lines of those that have some.
    seen: Mutex<HashMap<PathBuf, (Option<Stamp>, Option<Of>)>>,
    /// Those that breakpoints are set in, by their names in small letters, and which file it was.
    set: Mutex<HashMap<String, (Option<Stamp>, Arc<Pdb>)>>,
}

impl Near {
    /// Breakpoints are set in this module, so what is asked there has to be understood before it loads.
    pub fn keep(&self, name: &str, file: Option<Stamp>, pdb: Arc<Pdb>) {
        self.set.lock().unwrap().insert(name.to_lowercase(), (file, pdb));
    }
    pub fn pdb(&self, name: &str) -> Option<Arc<Pdb>> {
        self.set.lock().unwrap().get(&name.to_lowercase()).map(|k| k.1.clone())
    }
    /// Whether the PDB of this very file is there.
    pub fn has(&self, name: &str, file: Stamp) -> bool {
        self.set.lock().unwrap().get(&name.to_lowercase()).is_some_and(|k| k.0 == Some(file))
    }
}

/// What a job needs to look for them.
#[derive(Clone)]
pub(super) struct Search {
    /// The program that they belong to.
    program: Option<PathBuf>,
    pub roots: Roots,
    pub options: Options,
    near: Arc<Near>,
    /// Those that are open already.
    not: Vec<String>,
}

impl Search {
    /// Around the program that is debugged, or else around the active file.
    pub fn new(app: &App) -> Self {
        let view = app.debug.view().filter(|v| v.alive()).map(|v| v.program.clone());
        let program = view.or_else(|| app.doc()?.buffer.path.clone());
        let roots = program.as_ref().and_then(|p| app.project_of(p)).map(|p| p.roots.clone()).unwrap_or_default();
        let options = Options { folders: app.settings.symbol_folders.clone(), cache: crate::ui::app::symbol_cache(), grounds: roots.folders.clone(), ..Default::default() };
        let not = app.docs.iter().flat_map(|d| d.lines.modules.iter().map(|m| m.name.to_lowercase()).chain([d.name.to_lowercase()])).collect();
        Self { program, roots, options, near: app.source.near.clone(), not }
    }

    /// The modules whose PDB names a file, with the paths they lie at. Reads the disk, so only jobs ask.
    pub fn with(&self, file: &str, here: Option<&Path>, token: &Token) -> Vec<(PathBuf, Of, FileId)> {
        // Every module has the headers of the compiler.
        let Some(program) = self.program.as_ref().filter(|_| ground::whose(file).is_none()) else { return vec![] };
        let begun = Instant::now();
        let folder = program.parent().map(Path::to_path_buf);
        let roots = Roots { beside: folder.iter().cloned().collect(), ..self.roots.clone() };
        // Other programs never come into this one.
        let ends = if program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { &[".dll"][..] } else { &[".dll", ".exe"] };
        let mut all: Vec<PathBuf> = folder.iter().flat_map(|f| ground::beside(f, ends)).collect();
        all.extend(ground::of(&roots).iter().flat_map(|g| g.ending(ends)));
        // Of several builds of one library that beside the program is the one it loads.
        let apart = |p: &Path| p.components().zip(program.components()).take_while(|(a, b)| a == b).count();
        all.sort_by_key(|p| Reverse(apart(p)));
        let mut seen = self.not.clone();
        all.retain(|p| {
            let name = p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
            let new = !seen.contains(&name);
            seen.push(name);
            new
        });
        let named = |path: PathBuf| {
            let of = self.open(&path, token)?;
            let id = of.pdb.like(file, here)?;
            Some((path, of, id))
        };
        all.into_iter().take(MOST).take_while(|_| begun.elapsed() < LONGEST && !token.cancelled()).filter_map(named).collect()
    }

    /// The files of the user that a path from somewhere else can mean.
    pub fn files(&self, path: &str) -> Vec<PathBuf> {
        let beside = self.program.iter().filter_map(|p| p.parent()).map(Path::to_path_buf).collect();
        ground::of(&Roots { beside, ..self.roots.clone() }).iter().flat_map(|g| g.like(path, 2)).collect()
    }

    fn open(&self, path: &Path, token: &Token) -> Option<Of> {
        let now = stamp(path);
        if let Some((was, of)) = self.near.seen.lock().unwrap().get(path)
            && *was == now
        {
            return of.clone();
        }
        let of = open(path, &self.options, self.roots.clone(), token);
        if !token.cancelled() {
            self.near.seen.lock().unwrap().insert(path.into(), (now, of.clone()));
        }
        of
    }
}
