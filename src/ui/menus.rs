//! The menus of the bytes, the listing, the pseudocode and the source. All have the same groups in the same
//! order, so whoever knows one finds the way in the others: where to go, what to say about the place, when to stop
//! there, what to change and what to copy. What is rare stands under "More", and what does not apply is left out.
use super::{
    commands::{self, Cmd, Def},
    doc::{Action, Doc},
    panels::{common::capital, types::title},
    widgets::{hline, menu_item, ph, submenu},
};
use crate::re::disasm::{Flow, Insn};
use eframe::egui::{ScrollArea, Ui};

/// So much of the window stays free above and below a menu.
const AIR: f32 = 28.0;
/// Characters of a name in a menu.
const NAME: usize = 22;

pub enum Item {
    Row { icon: &'static str, label: String, keys: String, act: Does },
    Sub { icon: &'static str, label: &'static str, all: Vec<Item> },
    Line,
}

pub enum Does {
    Act(Action),
    /// Known to whoever made the menu.
    Own(usize),
}

/// The groups in their order.
#[derive(Default)]
pub struct Menu {
    /// What a hand looks for at the very top, such as Copy among bytes.
    pub top: Vec<Item>,
    pub go: Vec<Item>,
    pub know: Vec<Item>,
    pub stop: Vec<Item>,
    pub change: Vec<Item>,
    pub copy: Vec<Item>,
    pub more: Vec<Item>,
}

/// Makes rows of commands.
pub struct Table(Vec<Def>);

impl Default for Table {
    fn default() -> Self {
        Self(commands::all())
    }
}

impl Table {
    /// A command by its own name.
    pub fn row(&self, cmd: Cmd) -> Item {
        let name = self.0.iter().find(|d| d.cmd == cmd).map_or("", |d| d.name.trim_start_matches("Debug: "));
        self.named(cmd, &capital(name))
    }

    /// A bookmark is taken away by what sets it, and the menu says which of both it does.
    pub fn bookmark(&self, doc: &super::doc::Doc) -> Item {
        let at = doc.focus().start;
        self.named(Cmd::Bookmark, if doc.bookmarks.iter().any(|b| b.start == at) { "Remove bookmark" } else { "Add bookmark" })
    }

    /// Take back a type that the user has set here, if there is one.
    pub fn untype(&self, doc: &Doc) -> Option<Item> {
        Some(self.named(Cmd::Untype, &format!("Remove type {}", short(&title(doc.own_type()?)))))
    }

    /// Where the bytes at the cursor lead, and for code what it is called and that the disassembly shows it.
    /// `runs`: where a pointer of the program leads is known only when it is asked for.
    pub fn follow(&self, doc: &Doc, runs: bool) -> Vec<Item> {
        let Some(to) = doc.code_from_data() else {
            let follow = (runs || doc.follow_target().is_some()).then(|| self.row(Cmd::Follow));
            return follow.into_iter().chain([self.row(Cmd::FollowInTab), self.row(Cmd::FollowBeside)]).collect();
        };
        let whom = called(doc, to);
        vec![
            item(ph::ARROW_ELBOW_DOWN_RIGHT, &format!("Show {whom} in the disassembly"), Action::Disassemble(to)),
            self.named(Cmd::FollowInTab, &format!("Open {whom} in a new tab")),
            self.named(Cmd::FollowBeside, &format!("Open {whom} beside")),
        ]
    }

    pub fn named(&self, cmd: Cmd, label: &str) -> Item {
        self.act(cmd, label, Action::Run(cmd))
    }

    /// Looks like the command, and does this.
    pub fn act(&self, cmd: Cmd, label: &str, act: Action) -> Item {
        let d = self.0.iter().find(|d| d.cmd == cmd);
        Item::Row { icon: d.map_or("", |d| d.icon), label: label.into(), keys: d.map(Def::menu_keys).unwrap_or_default(), act: Does::Act(act) }
    }

    /// The breakpoint of an instruction, or of the bytes at the cursor.
    pub fn breakpoint(&self, set: bool, code: bool) -> Item {
        let toggle = self.named(Cmd::ToggleBreakpoint, if set { "Remove breakpoint" } else { "Set breakpoint" });
        let more = if code { [self.named(Cmd::Condition, "Condition…"), self.row(Cmd::LogHere)] } else { [self.row(Cmd::BreakOnWrite), self.row(Cmd::BreakOnUse)] };
        sub(ph::RECORD, "Breakpoint", [toggle].into_iter().chain(more).collect())
    }

    /// Who uses what the place is about, and with `line` who uses the place itself, if that is something else.
    pub fn references(&self, doc: &Doc, whom: u64, line: u64) -> (Item, Option<Item>) {
        let label = match name(doc, whom) {
            Some(n) => format!("Find references to {n}"),
            None if whom != line => format!("Find references to {whom:X}"),
            None => "Find references".into(),
        };
        (self.act(Cmd::Xrefs, &label, Action::FindRefs(whom)), (whom != line).then(|| item(ph::GIT_BRANCH, "Find references to this line", Action::FindRefs(line))))
    }

    pub fn rename(&self, doc: &Doc, whom: u64, line: u64) -> Item {
        let label = match name(doc, whom) {
            // A long name ends with one already.
            Some(n) => format!("Rename {}…", n.trim_end_matches('…')),
            None if whom != line => format!("Name {whom:X}…"),
            None => "Name this address…".into(),
        };
        self.act(Cmd::Rename, &label, Action::AskName(whom))
    }
}

pub fn item(icon: &'static str, label: &str, act: Action) -> Item {
    Item::Row { icon, label: label.into(), keys: String::new(), act: Does::Act(act) }
}

pub fn own(icon: &'static str, label: &str, keys: &str, which: usize) -> Item {
    Item::Row { icon, label: label.into(), keys: keys.into(), act: Does::Own(which) }
}

pub fn sub(icon: &'static str, label: &'static str, all: Vec<Item>) -> Item {
    Item::Sub { icon, label, all }
}

fn name(doc: &Doc, va: u64) -> Option<String> {
    doc.image.as_ref()?.name_at(va).map(short)
}

fn short(name: &str) -> String {
    if name.chars().count() > NAME { name.chars().take(NAME - 1).chain(['…']).collect() } else { name.into() }
}

/// What a place is called in a menu or a message: its name, else its address.
pub fn called(doc: &Doc, at: u64) -> String {
    let va = doc.va(at);
    va.and_then(|va| name(doc, va)).unwrap_or_else(|| format!("{:X}", va.unwrap_or(at)))
}

impl Doc {
    /// Whom an instruction is about, for giving a name and for finding references. A line that has a name, such as
    /// the first one of a function, is meant itself, even if it only leads on to another function. Else it is where
    /// a branch or call goes.
    pub fn whom(&self, i: &Insn) -> u64 {
        let named = self.image.as_ref().is_some_and(|m| m.name_at(i.va).is_some());
        i.target.filter(|_| !named && matches!(i.flow, Flow::Jump | Flow::Cond | Flow::Call)).unwrap_or(i.va)
    }

    /// The same for the place at the cursor. Between instructions, or inside of one, that is the place itself.
    pub fn subject(&self) -> Option<u64> {
        let at = self.focus().start;
        let here = self.va(at)?;
        let to = self.insn_at(at).filter(|_| self.in_code()).map(|i| (i.va, self.whom(&i)));
        Some(to.filter(|(line, whom)| line != whom).map_or(here, |t| t.1))
    }
}

impl Menu {
    /// Draw it. Returns what was chosen of what only the caller knows.
    pub fn show(self, ui: &mut Ui, width: f32, actions: &mut Vec<Action>) -> Option<usize> {
        let mut all = vec![];
        let more = if self.more.is_empty() { vec![] } else { vec![sub(ph::DOTS_THREE, "More", self.more)] };
        let mut copy = self.copy;
        copy.extend(more);
        for group in [self.top, self.go, self.know, self.stop, self.change, copy] {
            all.push(Item::Line);
            all.extend(group);
        }
        rows(ui, width, all, actions)
    }
}

fn rows(ui: &mut Ui, width: f32, all: Vec<Item>, actions: &mut Vec<Action>) -> Option<usize> {
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 1.0;
    let mut chosen = None;
    let high = ui.ctx().content_rect().height() - AIR;
    // Only in a very small window there is anything to scroll.
    ScrollArea::vertical().max_height(high).min_scrolled_height(high).show(ui, |ui| {
        // No line at the ends, and only one between two groups.
        let (mut line, mut any) = (false, false);
        for i in all {
            if matches!(i, Item::Line) {
                line = any;
                continue;
            }
            if std::mem::take(&mut line) {
                ui.add_space(3.0);
                hline(ui);
                ui.add_space(3.0);
            }
            any = true;
            match i {
                Item::Row { icon, label, keys, act } => {
                    if menu_item(ui, icon, &label, &keys) {
                        match act {
                            Does::Act(a) => actions.push(a),
                            Does::Own(n) => chosen = Some(n),
                        }
                    }
                }
                Item::Sub { icon, label, all } => submenu(ui, icon, label, |ui| chosen = rows(ui, 270.0, all, actions).or(chosen)),
                Item::Line => {}
            }
        }
    });
    chosen
}
