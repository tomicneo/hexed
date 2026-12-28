//! Every command, once: the palette, shortcuts, menus and help all read this table.
//!
//! A command with an owner other than the app itself is carried out by that file's `run`.
use super::{debug, look::Look, panels::Panel, widgets::ph};
use crate::{core::export::Format, dbg::{View, moment::When}};
use eframe::egui::{Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Palette,
    Open,
    Save,
    SaveAs,
    Reload,
    Close,
    NextTab,
    PrevTab,
    Undo,
    Redo,
    Copy,
    CopyAs(Format),
    CopyOffset,
    Paste,
    SelectAll,
    SaveSelection,
    Goto,
    GotoSymbol,
    Back,
    Forward,
    Follow,
    /// The same in another pane, which stays there.
    FollowInTab,
    /// The same where both can be seen.
    FollowBeside,
    Find,
    FindNext,
    FindPrev,
    Xrefs,
    Bookmark,
    Signature,
    UniqueSignature,
    Transform,
    Nop,
    InvertBranch,
    ForceBranch,
    Revert,
    ExportPatches,
    Compare,
    EndCompare,
    NextDiff,
    PrevDiff,
    Show(Panel),
    ToggleLeft,
    ToggleRight,
    ToggleInsert,
    ToggleEndian,
    Rename,
    InterpretAs,
    Untype,
    AddNote,
    LoadSymbols,
    DownloadSymbols,
    /// Start, or carry on when stopped.
    DebugRun,
    DebugAttach,
    DebugPause,
    DebugStop,
    DebugDetach,
    DebugRestart,
    StepInto,
    StepOver,
    StepOut,
    RunToCursor,
    ToggleBreakpoint,
    /// Show the instruction the program is stopped at.
    ShowNext,
    ToggleDebugPanel,
    FocusDebugPanel,
    /// Type a question about the program.
    Ask,
    /// Write a line into the log here instead of stopping.
    LogHere,
    Condition,
    LookBack,
    LookAhead,
    /// Record the function the program is in, step by step.
    Record,
    RunUntil,
    WhereFrom,
    ThisIsInput,
    GoOnHere,
    /// Out of system code, back to the user's.
    RunOut,
    RunToNew,
    FlipBranch,
    Skip,
    Hold,
    KeepValue,
    Learn,
    NewRound,
    /// Drop what was seen of this file.
    Forget,
    Rewrite,
    TypeFromUse,
    /// From the file to where the program has it in memory, and back.
    SamePlace,
    CompareModule,
    ModuleAsFile,
    BreakOnWrite,
    BreakOnUse,
    /// Events, which have no place.
    StopAtThrow,
    StopAtLoad,
    StopAtThread,
    StopAtText,
    /// For every reference in the list.
    StopAtAll,
    LogAll,
    /// Go to the conversation.
    Assistant,
    AssistantSetup,
    /// What is selected, or the function at the cursor.
    Explain,
    WhyStopped,
    /// What the assistant asks for.
    AllowOnce,
    Deny,
    /// Go to the classes.
    Classes,
    /// What is at the cursor, as an object among them.
    ClassHere,
    NewClass,
    ImportClasses,
    ExportClasses,
    /// Of the field chosen there.
    WhoWrites,
    WhoUses,
    /// Of the class that is shown.
    WorkOutFields,
    /// Of a type or variable, or the line of an instruction.
    Definition,
    /// Of the function at the cursor, or back to its instructions.
    Pseudocode,
    /// The function as boxes that lead into each other, or as a list again.
    Graph,
    /// Offsets from the place at the cursor, or as usual again.
    CountFromHere,
    /// Along the array or list that the way here led through.
    NextSibling,
    PrevSibling,
    ToggleToolbar,
    ToggleGutter,
    ToggleStructures,
    /// Among the bytes, or beside the rows.
    StructureNames,
    Columns(u16),
    Preferences,
    Theme,
    NextTheme,
    FullLight,
    Shortcuts,
}

pub struct Def {
    pub cmd: Cmd,
    pub name: String,
    pub icon: &'static str,
    pub key: Option<KeyboardShortcut>,
    /// The key in the set that is like x64dbg.
    pub other: Option<KeyboardShortcut>,
    /// Works without a file open.
    pub global: bool,
    /// Works while a text field has the keyboard.
    pub anywhere: bool,
    /// Whose `run` carries it out.
    pub by: By,
}

/// The file a command belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By {
    App,
    Dock,
    Moment,
    Debug,
    Session,
    Learn,
    Unpack,
    Shape,
    Change,
    Source,
    Trail,
    Assistant,
    Classes,
}

/// Which set of shortcuts is in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Hands {
    #[default]
    Hexed,
    X64dbg,
}

thread_local! {
    /// Set by the app from the settings, so that every menu and tooltip names the right key.
    static HANDS: Cell<Hands> = const { Cell::new(Hands::Hexed) };
}

pub fn set_hands(h: Hands) {
    HANDS.set(h);
}
pub fn hands() -> Hands {
    HANDS.get()
}

impl Def {
    /// The key in the set in use.
    pub fn shortcut(&self) -> Option<KeyboardShortcut> {
        match hands() {
            Hands::Hexed => self.key,
            Hands::X64dbg => self.other,
        }
    }
    pub fn keys(&self) -> String {
        self.shortcut().as_ref().map(keys).unwrap_or_default()
    }
    /// The same for a menu, with the single letter where it has no others.
    pub fn menu_keys(&self) -> String {
        let letter = || SINGLE.iter().find(|s| s.2 == self.cmd).map(|s| s.1.to_uppercase());
        self.shortcut().as_ref().map(keys).or_else(letter).unwrap_or_default()
    }
    /// What other programs call it, for those who look for that.
    pub fn also(&self) -> &'static [&'static str] {
        use Cmd::*;
        match self.cmd {
            DebugRun => &["start", "go", "resume", "launch"],
            DebugAttach => &["attach to a program", "look at a program", "process", "debug it"],
            DebugPause => &["interrupt", "suspend"],
            DebugStop => &["kill", "terminate", "end", "quit"],
            RunToCursor => &["run to selection"],
            ToggleBreakpoint => &["breakpoint", "bp", "bpx", "int3"],
            Condition => &["conditional breakpoint", "stop here when it holds", "stop when it is true"],
            RunUntil => &["run until it holds", "run until it is true"],
            BreakOnWrite => &["stop when it changes", "stop when these bytes are written", "changes", "who writes it", "break", "watch", "memory breakpoint", "hardware breakpoint", "data breakpoint"],
            BreakOnUse => &["stop when these bytes are used", "break", "watch", "memory breakpoint", "hardware breakpoint", "data breakpoint"],
            StopAtThrow => &["break on exceptions", "first chance exceptions", "crash"],
            StopAtLoad => &["break on dll load", "library", "sxe ld"],
            StopAtThread => &["break on thread creation", "new thread"],
            StopAtText => &["break on debug string", "outputdebugstring"],
            LogHere => &["tracepoint", "logpoint", "trace"],
            Record => &["trace"],
            LookBack | LookAhead => &["time travel", "history"],
            GoOnHere => &["set eip", "set rip", "set new origin", "set next statement"],
            RunOut => &["run to user code", "just my code"],
            RunToNew => &["unpack", "oep"],
            SamePlace => &["show the same place in the file", "other tab", "sync"],
            ModuleAsFile => &["dump", "unpack"],
            Hold => &["freeze", "hold this thread", "let this thread run again", "unfreeze"],
            KeepValue => &["keep this value", "keep an eye on it", "evaluate"],
            Ask => &["ask", "question", "calculate", "watch"],
            Learn => &["coverage", "trace", "learn while it runs", "stop learning"],
            ShowNext => &["go to origin", "show next statement", "show next instruction", "where is it", "execution point", "instruction pointer", "rip"],
            FollowBeside => &["open side by side", "open to the side", "follow in new pane"],
            FollowInTab => &["follow in new tab", "duplicate tab", "another pseudocode", "another disassembly"],
            Rewrite => &["assemble", "patch"],
            AddNote => &["comment"],
            Rename => &["label"],
            Goto => &["jump to"],
            Show(Panel::Marks) => &["bookmarks and patches", "show bookmarks and patches", "comments"],
            Show(Panel::Template) => &["insights", "show insights", "guesses", "template", "script", "layout", "preset", "pattern"],
            Graph => &["flow chart", "control flow", "blocks", "boxes", "ida", "pseudocode graph", "pseudocode boxes"],
            Xrefs => &["xrefs", "cross references"],
            Assistant => &["go to the assistant", "ask", "ai", "chat", "claude", "gpt", "llm"],
            Explain => &["explain this", "ask", "ai", "chat", "claude", "gpt", "llm"],
            AssistantSetup => &["ai", "chat", "claude", "gpt", "llm"],
            InterpretAs => &["interpret as type"],
            Untype => &["undefine", "unset type", "clear type", "delete type", "not a type"],
            Classes => &["go to classes", "reclass", "struct"],
            ClassHere | NewClass | ImportClasses | ExportClasses | WorkOutFields => &["reclass", "struct"],
            WhoWrites | WhoUses => &["what writes", "what accesses", "reclass"],
            _ => &[],
        }
    }
}

pub fn owner(cmd: Cmd) -> By {
    use Cmd::*;
    match cmd {
        Rewrite | Graph => By::Dock,
        LookBack | LookAhead | Record | RunUntil | WhereFrom | GoOnHere | ThisIsInput => By::Moment,
        RunOut | Hold | KeepValue => By::Debug,
        ToggleBreakpoint | LogHere | Condition | BreakOnWrite | BreakOnUse | StopAtThrow | StopAtLoad | StopAtThread | StopAtText | StopAtAll | LogAll | FlipBranch | Skip | SamePlace => By::Session,
        Learn | NewRound | Forget => By::Learn,
        RunToNew | CompareModule | ModuleAsFile => By::Unpack,
        TypeFromUse => By::Shape,
        Save => By::Change,
        Definition | Pseudocode => By::Source,
        CountFromHere | NextSibling | PrevSibling => By::Trail,
        Assistant | AssistantSetup | Explain | WhyStopped | AllowOnce | Deny => By::Assistant,
        Classes | ClassHere | NewClass | ImportClasses | ExportClasses | WhoWrites | WhoUses | WorkOutFields => By::Classes,
        _ => By::App,
    }
}

/// Whether a command is about the program being debugged and means nothing without one.
pub fn needs_program(cmd: Cmd) -> bool {
    use Cmd::*;
    matches!(
        cmd,
        DebugPause | DebugStop | DebugDetach | DebugRestart | StepInto | StepOver | StepOut | RunToCursor | ShowNext | LookBack | LookAhead | Record | RunUntil | WhereFrom | ThisIsInput
            | GoOnHere | RunOut | RunToNew | FlipBranch | Skip | Hold | SamePlace | CompareModule | ModuleAsFile
    )
}

/// Why something cannot be done to a program that is only looked at, in the words of the button in the bar.
/// Whoever says it as a message offers the same with it, see `App::toast`.
pub const NEEDS: &str = "This needs the debugger. Debug it first";

/// Why there is nothing to show of a program.
pub const NO_PROGRAM: &str = "This belongs to the debugger. Start a program first";

/// Whether a command can be used now, or why not.
pub fn possible(cmd: Cmd, look: &Look, attached: bool) -> Result<(), &'static str> {
    use Cmd::*;
    if !needs_program(cmd) {
        return Ok(());
    }
    let Some(v) = look.now else { return Err("No program is being debugged") };
    match cmd {
        // Once it has ended, this puts the controls away.
        DebugStop => Ok(()),
        SamePlace => if v.alive() { Ok(()) } else { Err("The program is not running any more") },
        // These only read, and that works without the debugger as well.
        CompareModule | ModuleAsFile => Ok(()),
        _ if v.looks && v.alive() => debug::allowed(cmd, v, attached, When::Now),
        // These work with what is known already.
        ShowNext | LookBack | LookAhead | WhereFrom | ThisIsInput => Ok(()),
        FlipBranch | Skip | RunOut | RunToNew if look.moment.is_some_and(|m| m.when != When::Now) => Err("Go back to now first"),
        _ => debug::allowed(cmd, v, attached, look.moment.map_or(When::Now, |m| m.when)),
    }
}

/// What a switch is called now, which is what it does next. `live`: the memory of the program is in front.
pub fn switch(cmd: Cmd, learns: bool, now: Option<&View>, live: bool) -> Option<&'static str> {
    match cmd {
        Cmd::SamePlace => Some(same_place(live)),
        Cmd::Learn if learns => Some("Stop learning"),
        Cmd::Hold if now.is_some_and(|v| v.threads.iter().any(|t| t.id == v.thread && t.held)) => Some("Let this thread run again"),
        _ => None,
    }
}

/// What `SamePlace` is called where it is offered.
pub fn same_place(live: bool) -> &'static str {
    if live { "Show the same place in the file" } else { "Show the same place in the program" }
}

/// Letters that are not hex digits, usable where typing means nothing else. What it says in the
/// list of shortcuts, the keys, and the command.
const SINGLE: &[(&str, &str, Cmd)] = &[
    ("Go to address", "g", Cmd::Goto),
    ("Find references", "x", Cmd::Xrefs),
    ("Rename", "n", Cmd::Rename),
    ("Add note", ";", Cmd::AddNote),
    ("Read as a type", "y", Cmd::InterpretAs),
    ("Remove the type", "u", Cmd::Untype),
    ("Add bookmark", "m", Cmd::Bookmark),
    ("Transform", "t", Cmd::Transform),
    ("Find", "/", Cmd::Find),
    ("Go to the current instruction", "*", Cmd::ShowNext),
    ("Evaluate", "=", Cmd::Ask),
    ("Where this came from", "w", Cmd::WhereFrom),
    ("Record this function", "r", Cmd::Record),
    ("Count from here", ".", Cmd::CountFromHere),
    ("Open as a class", "o", Cmd::ClassHere),
    ("This list", "?", Cmd::Shortcuts),
];

/// The command behind a single letter.
pub fn single(c: char) -> Option<Cmd> {
    SINGLE.iter().find(|s| s.1.contains(c)).map(|s| s.2)
}
/// The keys of a command as a menu says them.
pub fn menu_keys(cmd: Cmd) -> String {
    all().iter().find(|d| d.cmd == cmd).map(Def::menu_keys).unwrap_or_default()
}
/// Name and keys of each, for the list of shortcuts.
pub fn singles() -> Vec<(String, String)> {
    let keys = |k: &str| k.to_uppercase().chars().map(String::from).collect::<Vec<_>>().join(" or ");
    SINGLE.iter().map(|s| (s.0.into(), keys(s.1))).collect()
}

/// The command of this name, which is how `phrase::Link::Command` says it.
pub fn named(name: &str) -> Option<Cmd> {
    all().into_iter().find(|d| d.name == name).map(|d| d.cmd)
}

/// Keys of the second set, where they differ.
fn like_x64dbg(cmd: Cmd) -> Option<(Modifiers, Key)> {
    use Cmd::*;
    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers::COMMAND;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;
    Some(match cmd {
        DebugRun => (NONE, Key::F9),
        DebugPause => (NONE, Key::F12),
        StepInto => (NONE, Key::F7),
        StepOver => (NONE, Key::F8),
        StepOut => (CTRL, Key::F9),
        RunToCursor => (NONE, Key::F4),
        DebugStop => (ALT, Key::F2),
        DebugRestart => (CTRL, Key::F2),
        ToggleBreakpoint => (NONE, Key::F2),
        LogHere => (CTRL.plus(SHIFT), Key::F9),
        Condition => (SHIFT, Key::F2),
        RunOut => (ALT, Key::F9),
        Rename => (NONE, Key::F6),
        AddNote => (SHIFT, Key::F6),
        Rewrite => (ALT, Key::F6),
        Definition => (ALT, Key::F12),
        Pseudocode => (NONE, Key::F5),
        // The same keys mean something harmless there, and would change bytes here.
        Xrefs => (CTRL, Key::R),
        Revert => (CTRL, Key::Backspace),
        Nop => (CTRL, Key::Num9),
        NextDiff => (NONE, Key::F11),
        PrevDiff => (SHIFT, Key::F11),
        _ => return None,
    })
}

pub fn keys(k: &KeyboardShortcut) -> String {
    let m = k.modifiers;
    let mac = cfg!(target_os = "macos");
    let mut s = String::new();
    for (on, name) in [(m.command || m.ctrl, if mac { "⌘" } else { "Ctrl " }), (m.alt, if mac { "⌥" } else { "Alt " }), (m.shift, if mac { "⇧" } else { "Shift " })] {
        if on {
            s.push_str(name);
        }
    }
    s + match k.logical_key {
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::Plus | Key::Equals => "+",
        Key::Minus => "-",
        Key::Comma => ",",
        k => k.name(),
    }
}

pub fn all() -> Vec<Def> {
    use Cmd::*;
    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers::COMMAND;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;
    let cs = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    let mut v = vec![];
    let mut add = |cmd, name: &str, icon, key: Option<(Modifiers, Key)>| {
        let global = matches!(cmd, Classes | Assistant | AssistantSetup | AllowOnce | Deny | DebugAttach | Palette | Open | Preferences | Theme | NextTheme | FullLight | Shortcuts | ToggleLeft | ToggleRight | ToggleToolbar);
        // These would take a key away from whoever is typing.
        let anywhere = !matches!(cmd, Undo | Redo | SelectAll | Back | Forward | NextSibling | PrevSibling | Follow | FollowInTab | FollowBeside | UniqueSignature | Nop | Transform | Rename | AddNote | ToggleInsert);
        let keys = |k: Option<(Modifiers, Key)>| k.map(|(m, k)| KeyboardShortcut::new(m, k));
        v.push(Def { cmd, name: name.into(), icon, key: keys(key), other: keys(like_x64dbg(cmd).or(key)), global, anywhere, by: owner(cmd) });
    };
    add(Palette, "Find anything", ph::MAGNIFYING_GLASS, Some((CTRL, Key::P)));
    add(Open, "Open file…", ph::FOLDER_OPEN, Some((CTRL, Key::O)));
    add(Save, "Save", ph::FLOPPY_DISK, Some((CTRL, Key::S)));
    add(SaveAs, "Save as…", ph::FLOPPY_DISK_BACK, Some((cs, Key::S)));
    add(Reload, "Reload from disk", ph::ARROWS_CLOCKWISE, None);
    add(Close, "Close file", ph::X, Some((CTRL, Key::W)));
    add(NextTab, "Next file", ph::CARET_RIGHT, Some((Modifiers::CTRL, Key::Tab)));
    add(PrevTab, "Previous file", ph::CARET_LEFT, Some((Modifiers::CTRL.plus(SHIFT), Key::Tab)));
    add(Undo, "Undo", ph::ARROW_COUNTER_CLOCKWISE, Some((CTRL, Key::Z)));
    add(Redo, "Redo", ph::ARROW_CLOCKWISE, Some((CTRL, Key::Y)));
    add(Copy, "Copy", ph::COPY, Some((CTRL, Key::C)));
    add(Paste, "Paste", ph::CLIPBOARD, Some((CTRL, Key::V)));
    add(SelectAll, "Select all", ph::SELECTION_ALL, Some((CTRL, Key::A)));
    add(CopyOffset, "Copy address", ph::HASH, Some((cs, Key::C)));
    for f in Format::ALL {
        add(CopyAs(f), &format!("Copy as {}", if f == Format::Hex { "hex".into() } else { f.label().to_string() }), ph::COPY_SIMPLE, None);
    }
    add(SaveSelection, "Save selection to file…", ph::EXPORT, None);
    add(Goto, "Go to address…", ph::ARROW_BEND_DOWN_RIGHT, Some((CTRL, Key::G)));
    add(GotoSymbol, "Go to symbol…", ph::AT, Some((cs, Key::O)));
    add(Back, "Go back", ph::ARROW_LEFT, Some((ALT, Key::ArrowLeft)));
    add(Forward, "Go forward", ph::ARROW_RIGHT, Some((ALT, Key::ArrowRight)));
    add(Follow, "Follow pointer or branch", ph::ARROW_ELBOW_DOWN_RIGHT, Some((NONE, Key::Enter)));
    add(FollowInTab, "Open in a new tab", ph::TABS, Some((SHIFT, Key::Enter)));
    add(FollowBeside, "Open beside", ph::SQUARE_SPLIT_HORIZONTAL, Some((CTRL, Key::Enter)));
    add(Find, "Find…", ph::MAGNIFYING_GLASS, Some((CTRL, Key::F)));
    add(FindNext, "Next match", ph::CARET_DOWN, Some((NONE, Key::F3)));
    add(FindPrev, "Previous match", ph::CARET_UP, Some((SHIFT, Key::F3)));
    add(Xrefs, "Find references to here", ph::GIT_BRANCH, Some((cs, Key::X)));
    add(Bookmark, "Add bookmark", ph::BOOKMARK_SIMPLE, Some((CTRL, Key::D)));
    add(Rename, "Rename address…", ph::PENCIL_SIMPLE, Some((NONE, Key::F2)));
    add(InterpretAs, "Read as a type…", ph::SHAPES, Some((CTRL, Key::K)));
    add(Untype, "Remove type", ph::ERASER, None);
    add(AddNote, "Add note…", ph::NOTE_PENCIL, Some((NONE, Key::F4)));
    add(LoadSymbols, "Load symbols from a PDB…", ph::FILE_PLUS, None);
    add(DownloadSymbols, "Download symbols", ph::DOWNLOAD_SIMPLE, None);
    add(DebugRun, "Debug: run or continue", ph::PLAY, Some((NONE, Key::F5)));
    add(DebugAttach, "Debug: open a running program…", ph::PLUGS_CONNECTED, None);
    add(DebugPause, "Debug: pause", ph::PAUSE, Some((NONE, Key::F6)));
    add(DebugStop, "Debug: stop the program", ph::STOP, Some((SHIFT, Key::F5)));
    add(DebugDetach, "Debug: detach and let it run", ph::PLUGS, None);
    add(DebugRestart, "Debug: restart", ph::ARROW_CLOCKWISE, Some((cs, Key::F5)));
    add(StepInto, "Debug: step into", ph::ARROW_LINE_DOWN, Some((NONE, Key::F11)));
    add(StepOver, "Debug: step over", ph::ARROW_ARC_RIGHT, Some((NONE, Key::F10)));
    add(StepOut, "Debug: step out", ph::ARROW_LINE_UP, Some((SHIFT, Key::F11)));
    add(RunToCursor, "Debug: run to cursor", ph::ARROW_LINE_RIGHT, Some((CTRL, Key::F10)));
    add(ToggleBreakpoint, "Toggle breakpoint", ph::RECORD, Some((NONE, Key::F9)));
    add(ShowNext, "Debug: go to the current instruction", ph::CROSSHAIR_SIMPLE, Some((ALT, Key::Home)));
    add(ToggleDebugPanel, "Toggle debugger panel", ph::SQUARE_SPLIT_VERTICAL, Some((CTRL, Key::J)));
    add(FocusDebugPanel, "Go to debugger panel", ph::SQUARE_SPLIT_VERTICAL, Some((cs, Key::J)));
    add(Ask, "Evaluate…", ph::EQUALS, Some((cs, Key::A)));
    add(LogHere, "Log here and go on…", ph::SCROLL, Some((SHIFT, Key::F9)));
    add(Condition, "Breakpoint condition…", ph::FUNNEL_SIMPLE, Some((CTRL, Key::F9)));
    add(LookBack, "Debug: look back", ph::REWIND, Some((ALT, Key::F10)));
    add(LookAhead, "Debug: look ahead", ph::FAST_FORWARD, Some((ALT, Key::F11)));
    add(Record, "Debug: record this function", ph::FILM_STRIP, Some((CTRL, Key::F11)));
    add(RunUntil, "Debug: run until…", ph::HOURGLASS, None);
    add(WhereFrom, "Where this came from", ph::ARROW_BEND_UP_LEFT, None);
    add(ThisIsInput, "This is the input", ph::DROP, None);
    add(GoOnHere, "Debug: go on from here", ph::ARROW_ELBOW_DOWN_RIGHT, None);
    add(RunOut, "Debug: run back to your code", ph::SIGN_OUT, None);
    add(RunToNew, "Debug: run to new code", ph::PACKAGE, None);
    add(FlipBranch, "Debug: take the other way", ph::SHUFFLE, None);
    add(Skip, "Debug: skip this instruction", ph::SKIP_FORWARD, None);
    add(Hold, "Hold this thread", ph::HAND_PALM, None);
    add(KeepValue, "Watch this value", ph::BINOCULARS, None);
    add(Learn, "Learn while it runs", ph::GRADUATION_CAP, None);
    add(NewRound, "New round…", ph::ARROWS_CLOCKWISE, None);
    add(Forget, "Forget what was seen", ph::ERASER, None);
    add(Rewrite, "Rewrite instruction…", ph::PENCIL_LINE, Some((SHIFT, Key::F2)));
    add(TypeFromUse, "Make a type from how this is used", ph::SHAPES, None);
    add(SamePlace, "Show the same place in the program", ph::SWAP, None);
    add(CompareModule, "Compare this module with its file", ph::GIT_DIFF, None);
    add(ModuleAsFile, "Open this module as a file", ph::FILE_PLUS, None);
    add(BreakOnWrite, "Stop when it is written", ph::PENCIL_SIMPLE_LINE, None);
    add(BreakOnUse, "Stop when it is used", ph::EYE, None);
    add(StopAtThrow, "Stop at every exception", ph::WARNING_CIRCLE, None);
    add(StopAtLoad, "Stop when a module loads", ph::PACKAGE, None);
    add(StopAtThread, "Stop when a thread starts", ph::ARROWS_SPLIT, None);
    add(StopAtText, "Stop when the program prints a text", ph::CHAT_TEXT, None);
    add(StopAtAll, "Stop at all of these", ph::RECORD, None);
    add(LogAll, "Log all of these", ph::SCROLL, None);
    add(Explain, "Explain with the assistant", ph::SPARKLE, Some((cs, Key::E)));
    add(WhyStopped, "Explain why it stopped", ph::SPARKLE, None);
    add(Assistant, "Show assistant", ph::SPARKLE, Some((CTRL, Key::L)));
    add(AssistantSetup, "Set up the assistant…", ph::SHIELD_CHECK, None);
    add(AllowOnce, "Allow what the assistant asks", ph::CHECK, Some((cs, Key::Y)));
    add(Deny, "Deny what the assistant asks", ph::PROHIBIT, Some((cs, Key::N)));
    add(Classes, "Show classes", ph::CUBE, Some((CTRL, Key::M)));
    add(ClassHere, "Open as a class", ph::CUBE, Some((cs, Key::M)));
    add(NewClass, "New class", ph::PLUS, None);
    add(ImportClasses, "Import classes from ReClass…", ph::DOWNLOAD_SIMPLE, None);
    add(ExportClasses, "Export classes…", ph::EXPORT, None);
    add(WhoWrites, "Find out who writes this field", ph::PENCIL_SIMPLE_LINE, None);
    add(WhoUses, "Find out who uses this field", ph::EYE, None);
    add(WorkOutFields, "Work out its fields", ph::SHAPES, None);
    add(Definition, "Show definition", ph::BOOK_OPEN_TEXT, Some((NONE, Key::F12)));
    add(Pseudocode, "Show pseudocode", ph::BRACKETS_CURLY, Some((CTRL, Key::F5)));
    add(Graph, "Switch between list and graph", ph::GRAPH, None);
    add(CountFromHere, "Count from here", ph::RULER, None);
    add(NextSibling, "Next sibling", ph::ARROW_DOWN, Some((ALT, Key::ArrowDown)));
    add(PrevSibling, "Previous sibling", ph::ARROW_UP, Some((ALT, Key::ArrowUp)));
    add(Signature, "Copy signature of selection", ph::FINGERPRINT, None);
    add(UniqueSignature, "Copy unique signature at cursor", ph::FINGERPRINT_SIMPLE, Some((CTRL, Key::U)));
    add(Transform, "Transform selection…", ph::MAGIC_WAND, Some((CTRL, Key::T)));
    add(Nop, "Replace with NOPs", ph::PROHIBIT, Some((CTRL, Key::N)));
    add(InvertBranch, "Invert conditional branch", ph::ARROWS_LEFT_RIGHT, None);
    add(ForceBranch, "Always take branch", ph::ARROW_FAT_LINE_RIGHT, None);
    add(Revert, "Revert to original bytes", ph::CLOCK_COUNTER_CLOCKWISE, Some((CTRL, Key::R)));
    add(ExportPatches, "Copy patch list", ph::LIST_BULLETS, None);
    add(Compare, "Compare with another file…", ph::GIT_DIFF, Some((cs, Key::D)));
    add(EndCompare, "Stop comparing", ph::X_SQUARE, None);
    add(NextDiff, "Next difference", ph::CARET_DOUBLE_DOWN, Some((NONE, Key::F8)));
    add(PrevDiff, "Previous difference", ph::CARET_DOUBLE_UP, Some((SHIFT, Key::F8)));
    for (i, p) in Panel::ALL.into_iter().enumerate() {
        let key = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7][i];
        add(Show(p), &format!("Show {}", p.about().to_lowercase()), p.icon(), Some((CTRL, key)));
    }
    add(ToggleLeft, "Toggle side panel", ph::SIDEBAR_SIMPLE, Some((CTRL, Key::B)));
    add(ToggleRight, "Toggle inspector and code", ph::SQUARE_SPLIT_HORIZONTAL, Some((CTRL, Key::I)));
    add(ToggleToolbar, "Toggle toolbar", ph::ROWS, None);
    add(ToggleInsert, "Toggle insert mode", ph::CURSOR_TEXT, Some((NONE, Key::Insert)));
    add(ToggleEndian, "Toggle endianness", ph::ARROWS_DOWN_UP, Some((CTRL, Key::E)));
    add(ToggleGutter, "Toggle offsets or virtual addresses", ph::LIST_NUMBERS, None);
    add(ToggleStructures, "Mark where structures begin and end", ph::BRACKETS_SQUARE, Some((cs, Key::K)));
    add(StructureNames, "Structure names inside or beside the bytes", ph::TEXT_ALIGN_LEFT, None);
    for n in [0, 8, 16, 24, 32] {
        add(Columns(n), &if n == 0 { "Fit columns to window".into() } else { format!("Show {n} columns") }, ph::COLUMNS, None);
    }

    add(Preferences, "Preferences…", ph::SLIDERS_HORIZONTAL, Some((CTRL, Key::Comma)));
    add(Theme, "Theme…", ph::PALETTE, None);
    add(NextTheme, "Next theme", ph::PALETTE, None);
    add(FullLight, "Lantern: full light while working", ph::LAMP, None);
    add(Shortcuts, "Keyboard shortcuts", ph::KEYBOARD, Some((NONE, Key::F1)));
    v
}

pub fn keys_for(cmd: Cmd) -> String {
    shortcut_for(cmd).as_ref().map(keys).unwrap_or_default()
}
/// The key itself, for a list that handles a command of its own accord.
pub fn shortcut_for(cmd: Cmd) -> Option<KeyboardShortcut> {
    all().iter().find(|d| d.cmd == cmd).and_then(Def::shortcut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::panes::Do;

    #[test]
    fn shortcuts_are_unique() {
        for hands in [Hands::Hexed, Hands::X64dbg] {
            set_hands(hands);
            let v = all();
            for (i, a) in v.iter().enumerate() {
                for b in &v[i + 1..] {
                    assert!(a.shortcut().is_none() || a.shortcut() != b.shortcut(), "{} and {} share a shortcut for {hands:?}", a.name, b.name);
                    assert_ne!(a.name, b.name);
                }
            }
        }
    }

    /// `App::shortcuts` comes first, so a command would take the key away from the panes.
    /// Whoever types what a command was called before still finds it.
    #[test]
    fn old_names_lead_to_the_new_ones() {
        for (old, cmd) in [
            ("interpret as type", Cmd::InterpretAs), ("ask", Cmd::Ask), ("keep this value", Cmd::KeepValue), ("keep an eye", Cmd::KeepValue), ("stop when these bytes are written", Cmd::BreakOnWrite),
            ("stop when these bytes are used", Cmd::BreakOnUse), ("explain this", Cmd::Explain), ("go to the assistant", Cmd::Assistant), ("go to classes", Cmd::Classes), ("learn while", Cmd::Learn), ("hold this", Cmd::Hold), ("run until it holds", Cmd::RunUntil), ("stop here when it holds", Cmd::Condition), ("attach", Cmd::DebugAttach), ("look", Cmd::DebugAttach), ("process", Cmd::DebugAttach),
            ("bookmarks and patches", Cmd::Show(Panel::Marks)), ("insights", Cmd::Show(Panel::Template)), ("script", Cmd::Show(Panel::Template)), ("layout", Cmd::Show(Panel::Template)), ("preset", Cmd::Show(Panel::Template)), ("pattern", Cmd::Show(Panel::Template)),
        ] {
            let d = all().into_iter().find(|d| d.cmd == cmd).unwrap();
            assert!(d.also().iter().any(|a| a.starts_with(old)), "{old}");
        }
    }

    #[test]
    fn none_is_taken_from_the_panes() {
        let same = |k: KeyboardShortcut| (k.logical_key, k.modifiers.command || k.modifiers.ctrl, k.modifiers.shift, k.modifiers.alt);
        for hands in [Hands::Hexed, Hands::X64dbg] {
            set_hands(hands);
            for d in all() {
                for p in Do::ALL {
                    assert!(d.shortcut().is_none() || d.shortcut().map(same) != p.keys().map(same), "{} and {} share a shortcut for {hands:?}", d.name, p.label());
                    assert_ne!(d.name, p.label());
                }
            }
        }
    }

    #[test]
    fn a_menu_shows_the_letter_where_there_is_no_other_key() {
        set_hands(Hands::Hexed);
        assert_eq!([Cmd::WhereFrom, Cmd::CountFromHere, Cmd::Rename, Cmd::Xrefs, Cmd::Skip].map(menu_keys), ["W", ".", "F2", "Ctrl Shift X", ""]);
    }

    #[test]
    fn both_sets_of_keys() {
        let keys = |h| {
            set_hands(h);
            [Cmd::DebugRun, Cmd::StepOver, Cmd::ToggleBreakpoint, Cmd::Rename, Cmd::NextDiff, Cmd::Save].map(keys_for)
        };
        assert_eq!(keys(Hands::Hexed), ["F5", "F10", "F9", "F2", "F8", "Ctrl S"]);
        assert_eq!(keys(Hands::X64dbg), ["F9", "F8", "F2", "F6", "F11", "Ctrl S"]);
        // There F12 pauses the program.
        let of = |h, cmd| {
            set_hands(h);
            all().into_iter().find(|d| d.cmd == cmd).and_then(|d| d.shortcut()).map(|k| (k.modifiers.alt, k.logical_key))
        };
        assert_eq!([Hands::Hexed, Hands::X64dbg].map(|h| of(h, Cmd::Definition)), [Some((false, Key::F12)), Some((true, Key::F12))]);
        assert_eq!([Hands::Hexed, Hands::X64dbg].map(|h| of(h, Cmd::Graph)), [None, None]);
    }
}
