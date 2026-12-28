//! The way to the first line: what a command line says, folders with sources, and stopping at `main`.
use super::{Of, known, near, near::Search};
use crate::{
    core::jobs::Token,
    dbg::{Breakpoint, FirstStop, Launch, Place},
    re::{image::{Image, Symbol, SymbolKind}, source::ground},
    ui::{
        app::App,
        commands::Cmd,
        doc::{Action, Doc},
        panes::{Do, Preset, View},
        session::same_path,
    },
};
use eframe::egui::Context;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// What was asked for by the words that hexed was started with.
#[derive(Clone, PartialEq, Debug)]
enum Way {
    Files(Vec<PathBuf>),
    /// A program, and what it is to be started with.
    Program(PathBuf, String),
}

/// The words after hexed's own name. As with Visual Studio `/debugexe` says that a program and its
/// arguments follow, but it goes without saying if the words cannot all be files.
fn read(words: &[OsString], folder: &Path) -> Way {
    let said = words.first().and_then(|w| w.to_str()).is_some_and(|w| w.trim_start_matches(['/', '-']).eq_ignore_ascii_case("debugexe") && w.starts_with(['/', '-']));
    let words = if said { &words[1..] } else { words };
    // Written as the rest of hexed writes it, since `build/game.exe` and `..\\game.exe` work as well.
    let whole = |w: &OsString| std::path::absolute(folder.join(w)).unwrap_or_else(|_| folder.join(w));
    let program = words.first().map(whole).filter(|p| p.is_file() && p.extension().is_some_and(|e| ["exe", "com", "scr"].iter().any(|x| e.eq_ignore_ascii_case(x))));
    match program {
        Some(p) if said || words[1..].iter().any(|w| !whole(w).exists()) => Way::Program(p, words[1..].iter().map(|w| quoted(&w.to_string_lossy())).collect::<Vec<_>>().join(" ")),
        _ => Way::Files(words.iter().map(whole).collect()),
    }
}

/// One word so that a program gets it as one again. Backslashes mean something only before a quote.
fn quoted(word: &str) -> String {
    if !word.is_empty() && !word.contains([' ', '\t', '"']) {
        return word.into();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in word.chars() {
        if c == '"' {
            out.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out + "\""
}

/// Do what the words say that hexed was started with, typed in `folder`.
pub fn begin(app: &mut App, ctx: &Context, words: &[OsString], folder: &Path) {
    ground::started(folder.into());
    match read(words, folder) {
        Way::Files(all) => all.into_iter().for_each(|f| app.open(ctx, f)),
        Way::Program(program, arguments) => {
            let before = app.settings.launches.get(&program).cloned();
            let launch = before.unwrap_or(Launch { program: program.clone(), first_stop: FirstStop::Main, ..Default::default() });
            app.settings.launches.insert(program.clone(), Launch { arguments, folder: Some(folder.into()), ..launch });
            if ground::allowed(folder) && !program.starts_with(folder) {
                app.edit_file(ctx, &program, |p| name(&mut p.roots.folders, folder));
            }
            app.source.named = Some((program.clone(), false));
            app.open(ctx, program);
        }
    }
}

fn name(folders: &mut Vec<PathBuf>, folder: &Path) {
    if !folders.iter().any(|f| same_path(f, folder)) {
        folders.push(folder.into());
    }
}

/// A folder was dropped or named: sources are looked for in it.
pub fn folder(app: &mut App, ctx: &Context, folder: &Path) {
    let short = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
    if !ground::allowed(folder) {
        return app.say(ctx, format!("{short} is no folder with sources that hexed would search"), true);
    }
    let view = app.debug.view().filter(|v| v.alive()).map(|v| v.program.clone());
    let Some(program) = view.or_else(|| app.doc()?.buffer.path.clone()) else {
        ground::started(folder.into());
        return app.say(ctx, format!("Sources are looked for in {short}"), false);
    };
    app.edit_file(ctx, &program, |p| name(&mut p.roots.folders, folder));
    // Its PDB may be in there as well.
    let folders = app.project_of(&program).map(|p| p.roots.folders.clone()).unwrap_or_default();
    for d in app.docs.iter_mut().filter(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, &program))) {
        d.symbols_from.grounds = folders.clone();
        if d.missing_pdb().is_some() {
            d.learn(ctx);
        }
    }
    app.say(ctx, format!("Sources are also looked for in {short}"), false);
}

/// Whether the program of a document seems to have a `main` that can be shown.
pub fn has_main(doc: &Doc) -> bool {
    doc.lines.files.first().is_some_and(|f| ground::whose(f).is_none())
}

/// F5, F10 and F11 while nothing runs. Returns whether that was all there is to do. With another program in front they
/// start that one. A program that is only looked at is in nobody's way, but one that is debugged would end, so
/// then the dialog asks.
pub fn press(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    let ends = app.debug.debugged();
    if !matches!(cmd, Cmd::DebugRun | Cmd::StepInto | Cmd::StepOver) || ends && !app.elsewhere() || app.debug.look().looks_here(app.doc()) {
        return false;
    }
    let Some(doc) = app.doc().filter(|d| d.live.is_none() && d.image.is_some()) else { return false };
    let Some(path) = doc.buffer.path.clone() else { return false };
    let known = app.settings.launches.get(&path).filter(|_| !ends).cloned();
    match (cmd, known) {
        // The command line has said everything.
        (Cmd::DebugRun, Some(l)) if app.source.named.as_ref().is_some_and(|n| same_path(&n.0, &path)) => app.act(ctx, Action::Launch(l)),
        (Cmd::DebugRun, _) => return false,
        (_, Some(l)) => app.act(ctx, Action::Launch(Launch { first_stop: FirstStop::Main, ..l })),
        // Many a program that is looked at here should not run because of a slip of the finger.
        (_, None) => app.run(ctx, Cmd::DebugRun),
    }
    true
}

/// Once the program of the command line is open its text goes to the middle.
pub(super) fn poll(app: &mut App, ctx: &Context) {
    let Some((program, false)) = &app.source.named else { return };
    let Some(d) = app.doc().filter(|d| d.buffer.path.as_ref().is_some_and(|p| same_path(p, program)) && !d.lines.files.is_empty()) else { return };
    let main = d.image.as_ref().and_then(|i| i.symbols.iter().find(|s| MAINS.contains(&&*s.name) || s.name.ends_with("::main"))).map(|s| s.va);
    app.source.named.as_mut().unwrap().1 = true;
    // Nobody's own arrangement is changed.
    let untouched = app.panes.layout().main == Preset::Default.layout().main;
    app.act(ctx, if untouched { Action::Panes(Do::Apply(Preset::Source)) } else { Action::Reveal(View::Source) });
    if let Some(va) = main {
        // The code and the bytes beside the text are those of `main` as well.
        app.act(ctx, Action::GotoAddress(va));
        app.act(ctx, Action::Definition(Of::Insn(va)));
    }
}

// ---------------------------------------------------------------- At main

const MAINS: [&str; 4] = ["main", "wmain", "WinMain", "wWinMain"];

/// Where a name says that `main` is.
pub fn main_at(image: &Image) -> Option<u64> {
    let rank = |s: &Symbol| MAINS.iter().position(|m| s.name.trim_start_matches('_') == *m).filter(|_| s.kind != SymbolKind::Import);
    image.symbols.iter().filter_map(|s| Some((rank(s)?, s.va))).min().map(|s| s.1)
}

/// The first line of `main` in the user's own code, as an address in the module.
fn main_of(of: &known::Of, token: &Token) -> Option<u32> {
    let lines = &of.pdb.lines;
    let own: Vec<bool> = lines.files().iter().map(|f| ground::whose(f).is_none()).collect();
    let starts = lines.starts(token);
    let mut all: Vec<(String, u32)> = starts.iter().filter(|s| own.get(s.file as usize) == Some(&true)).filter_map(|s| Some((lines.function(s.code.start)?.0, s.code.start))).collect();
    all.retain(|(n, at)| lines.function(*at).is_some_and(|f| f.1.start == *at) && n.rsplit("::").next().is_some_and(|n| MAINS.contains(&n)));
    let plain = all.iter().find(|m| MAINS.contains(&&*m.0));
    // Rust calls it `game::main`. Of several nobody knows which one is meant.
    lines.ready(plain.or(if let [one] = &all[..] { Some(one) } else { None })?.1)
}

/// What a start at `main` needs to know before.
pub(super) struct Main {
    program: PathBuf,
    open: Option<known::Of>,
    search: Search,
}

impl Main {
    /// `fresh`: the file is another one than the document shows.
    pub fn new(app: &App, program: &Path, fresh: bool) -> Self {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        let doc = app.docs.iter().find(|d| !fresh && d.live.is_none() && d.buffer.path.as_ref().is_some_and(|p| same_path(p, program)));
        let open = doc.and_then(|d| d.lines.open().into_iter().find(|m| m.name.eq_ignore_ascii_case(&name)));
        Self { program: program.into(), open, search: Search::new(app) }
    }

    /// Reads the disk.
    pub fn find(self, token: &Token) -> Option<Breakpoint> {
        let of = self.open.or_else(|| near::open(&self.program, &self.search.options, self.search.roots.clone(), token))?;
        let name = self.program.file_name()?.to_string_lossy().to_lowercase();
        Some(Breakpoint { once: true, ..Breakpoint::at(Place::Module(name, main_of(&of, token)? as u64)) })
    }
}

/// How the engine is to start a program: it knows nothing of `main`. Where that is was looked up by
/// `points::hold_back`.
pub fn first(app: &mut App, ctx: &Context, l: Launch) -> (Launch, Option<Breakpoint>) {
    if l.first_stop != FirstStop::Main {
        return (l, None);
    }
    match app.source.main.take() {
        Some(b) => (Launch { first_stop: FirstStop::Never, ..l }, Some(b)),
        None => {
            app.say(ctx, "No main with a text is known, so it stops at its entry point", false);
            (Launch { first_stop: FirstStop::Entry, ..l }, None)
        }
    }
}

/// Whether a call is in somebody else's code, for a program that has some of the user's own.
pub fn theirs(doc: &Doc, va: u64) -> bool {
    has_main(doc) && super::line_at(doc, va).is_none_or(|l| ground::whose(&l.file).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_is_meant() {
        let d = std::env::temp_dir().join(format!("hexed-start-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["game.exe", "a.bin", "with space.exe"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let way = |words: &[&str]| read(&words.iter().map(OsString::from).collect::<Vec<_>>(), &d);
        let program = |f: &str, a: &str| Way::Program(d.join(f), a.into());
        let files = |f: &[&str]| Way::Files(f.iter().map(|f| d.join(f)).collect());
        assert_eq!(way(&[]), files(&[]));
        assert_eq!(way(&["game.exe"]), files(&["game.exe"]));
        assert_eq!(way(&["game.exe", "a.bin"]), files(&["game.exe", "a.bin"]));
        assert_eq!(way(&["a.bin", "gone.bin"]), files(&["a.bin", "gone.bin"]), "the first one is no program");
        assert_eq!(way(&["game.exe", "--level", "3"]), program("game.exe", "--level 3"));
        assert_eq!(way(&["/debugexe", "game.exe", "a.bin"]), program("game.exe", "a.bin"));
        assert_eq!(way(&["/DebugExe", "game.exe"]), program("game.exe", ""));
        assert_eq!(way(&["with space.exe", "a b", r#"say "x\""#, r"c:\d e\", ""]), program("with space.exe", r#""a b" "say \"x\\\"" "c:\d e\\" """#));
        std::fs::remove_dir_all(d).ok();
    }
}
