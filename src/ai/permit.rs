//! What the assistant may do, what it has to ask for, and what it never does.
//!
//! Every tool belongs to an area, and every area has a rule. A single tool can have a rule of its own.
//! What was allowed for one conversation is kept apart from the rules, and ends with it.
use super::tools::{self, Tool};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Area {
    /// Read files, code, and the memory and registers of the program.
    Look,
    /// Move the cursor, and bring views and files up.
    Show,
    /// Names, comments, types and bookmarks.
    Note,
    Points,
    /// Let the program run, step it, and pause it.
    Run,
    /// Registers and memory of the program.
    Change,
    /// Bytes of an open file.
    Edit,
    /// Start programs, attach to them, and end them.
    Start,
    /// Other files on this computer.
    Open,
}

impl Area {
    pub const ALL: [Area; 9] = [Area::Look, Area::Show, Area::Note, Area::Points, Area::Run, Area::Change, Area::Edit, Area::Start, Area::Open];
    /// Under which it is kept.
    fn key(self) -> &'static str {
        ["look", "show", "note", "points", "run", "change", "edit", "start", "open"][self as usize]
    }
    pub fn label(self) -> &'static str {
        ["Read", "Move around", "Names and notes", "Breakpoints", "Run and step", "Memory and registers", "Change files", "Start and end programs", "Open other files"][self as usize]
    }
    pub fn about(self) -> &'static str {
        [
            "Files, code, and the state of the program",
            "The cursor, views and tabs",
            "Names, comments, types and bookmarks",
            "Set, change and remove them",
            "Continue, step and pause the program",
            "Of the program while it is debugged",
            "Bytes of an open file. Saving stays with you",
            "Launch, attach, detach and stop",
            "Any file on this computer",
        ][self as usize]
    }
    /// As in "Always allow …".
    pub fn all(self) -> &'static str {
        ["all reading", "all moving around", "all names and notes", "everything with breakpoints", "all running and stepping", "all changes to memory and registers", "all changes to files", "starting and ending programs", "opening any file"][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Rule {
    Allow,
    #[default]
    Ask,
    Never,
}

impl Rule {
    pub const ALL: [Rule; 3] = [Rule::Allow, Rule::Ask, Rule::Never];
    fn key(self) -> &'static str {
        ["allow", "ask", "never"][self as usize]
    }
    pub fn label(self) -> &'static str {
        ["Allow", "Ask", "Never"][self as usize]
    }
    fn find(v: &Value) -> Option<Rule> {
        Self::ALL.into_iter().find(|r| Some(r.key()) == v.as_str())
    }
}

/// Rules that come with hexed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    LookOnly,
    AskFirst,
    DebugFreely,
    Everything,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::LookOnly, Preset::AskFirst, Preset::DebugFreely, Preset::Everything];
    pub fn label(self) -> &'static str {
        ["Look only", "Ask first", "Debug freely", "Everything"][self as usize]
    }
    pub fn about(self) -> &'static str {
        [
            "It reads and explains, and changes nothing",
            "It reads on its own, and asks before it does anything else",
            "It sets breakpoints, steps and takes notes on its own, and asks before it changes, starts or opens anything",
            "It never asks. Only for programs you would run anyway",
        ][self as usize]
    }
    pub fn rule(self, a: Area) -> Rule {
        match (self, a) {
            (_, Area::Look | Area::Show) | (Preset::Everything, _) | (Preset::DebugFreely, Area::Note | Area::Points | Area::Run) => Rule::Allow,
            (Preset::LookOnly, _) => Rule::Never,
            _ => Rule::Ask,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rules {
    areas: [Rule; 9],
    tools: BTreeMap<String, Rule>,
}

impl Default for Rules {
    fn default() -> Self {
        Self::from(Preset::AskFirst)
    }
}

impl From<Preset> for Rules {
    fn from(p: Preset) -> Self {
        Self { areas: Area::ALL.map(|a| p.rule(a)), tools: BTreeMap::new() }
    }
}

impl Rules {
    /// The preset these are, if nothing about it was changed.
    pub fn preset(&self) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| *self == Self::from(*p))
    }
    pub fn area(&self, a: Area) -> Rule {
        self.areas[a as usize]
    }
    /// Its tools follow, also those that had a rule of their own.
    pub fn set_area(&mut self, a: Area, r: Rule) {
        self.areas[a as usize] = r;
        self.tools.retain(|n, _| tools::find(n).is_none_or(|t| t.area != a));
    }
    /// The rule that a tool has for itself.
    pub fn own(&self, t: &Tool) -> Option<Rule> {
        self.tools.get(t.name).copied()
    }
    pub fn set(&mut self, t: &Tool, r: Rule) {
        if r == self.area(t.area) {
            self.tools.remove(t.name);
        } else {
            self.tools.insert(t.name.into(), r);
        }
    }
    pub fn of(&self, t: &Tool) -> Rule {
        self.own(t).unwrap_or(self.area(t.area))
    }

    pub fn save(&self) -> Value {
        let areas: Map<String, Value> = Area::ALL.iter().map(|a| (a.key().into(), self.area(*a).key().into())).collect();
        let tools: Map<String, Value> = self.tools.iter().map(|(n, r)| (n.clone(), r.key().into())).collect();
        serde_json::json!({"areas": areas, "tools": tools})
    }
    /// Whatever cannot be read is asked about.
    pub fn load(v: &Value) -> Self {
        let Some(areas) = v.get("areas").and_then(Value::as_object) else { return Self::default() };
        let tools = v.get("tools").and_then(Value::as_object).into_iter().flatten().map(|(n, r)| (n.clone(), Rule::find(r).unwrap_or_default()));
        let area = |a: Area| areas.get(a.key()).and_then(Rule::find).unwrap_or_default();
        Self { areas: Area::ALL.map(area), tools: tools.filter(|(n, _)| tools::find(n).is_some()).collect() }
    }
}

/// How far a yes goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lasts {
    Once,
    Chat,
    Always,
}

/// What was allowed for as long as a conversation lasts.
#[derive(Clone, Default, Debug)]
pub struct Grants {
    tools: HashSet<&'static str>,
    areas: HashSet<Area>,
}

impl Grants {
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.areas.is_empty()
    }
}

pub fn decide(rules: &Rules, grants: &Grants, t: &Tool) -> Rule {
    match rules.of(t) {
        Rule::Ask if grants.tools.contains(t.name) || grants.areas.contains(&t.area) => Rule::Allow,
        r => r,
    }
}

/// Remember a yes. `whole`: for everything in the tool's area.
pub fn allow(rules: &mut Rules, grants: &mut Grants, t: &'static Tool, lasts: Lasts, whole: bool) {
    match (lasts, whole) {
        (Lasts::Once, _) => {}
        (Lasts::Chat, true) => drop(grants.areas.insert(t.area)),
        (Lasts::Chat, false) => drop(grants.tools.insert(t.name)),
        (Lasts::Always, false) => rules.set(t, Rule::Allow),
        (Lasts::Always, true) => {
            // A tool that is never to be used was meant that way.
            let never: Vec<_> = tools::ALL.iter().filter(|x| x.area == t.area && rules.own(x) == Some(Rule::Never)).collect();
            rules.set_area(t.area, Rule::Allow);
            never.into_iter().for_each(|x| rules.set(x, Rule::Never));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(n: &str) -> &'static Tool {
        tools::find(n).unwrap()
    }

    #[test]
    fn nothing_that_changes_anything_is_allowed_from_the_start() {
        let (r, g) = (Rules::default(), Grants::default());
        for t in tools::ALL {
            let want = if matches!(t.area, Area::Look | Area::Show) { Rule::Allow } else { Rule::Ask };
            assert_eq!(decide(&r, &g, t), want, "{}", t.name);
        }
        assert_eq!(r.preset(), Some(Preset::AskFirst));
    }

    #[test]
    fn a_yes_goes_as_far_as_it_says() {
        let (mut r, mut g) = (Rules::default(), Grants::default());
        let (step, go, write) = (tool("step"), tool("continue"), tool("write_memory"));
        allow(&mut r, &mut g, step, Lasts::Once, true);
        assert_eq!(decide(&r, &g, step), Rule::Ask);
        allow(&mut r, &mut g, step, Lasts::Chat, false);
        assert_eq!([step, go, write].map(|t| decide(&r, &g, t)), [Rule::Allow, Rule::Ask, Rule::Ask]);
        allow(&mut r, &mut g, step, Lasts::Chat, true);
        assert_eq!([step, go, write].map(|t| decide(&r, &g, t)), [Rule::Allow, Rule::Allow, Rule::Ask]);
        assert_eq!(r, Rules::default(), "another conversation asks again");
        r.set(go, Rule::Never);
        assert_eq!(decide(&r, &g, go), Rule::Never, "what was allowed does not count against never");
        allow(&mut r, &mut Grants::default(), step, Lasts::Always, true);
        assert_eq!([step, go, write].map(|t| decide(&r, &Grants::default(), t)), [Rule::Allow, Rule::Never, Rule::Ask]);
        allow(&mut r, &mut g, write, Lasts::Always, false);
        assert_eq!((r.of(write), r.area(Area::Change)), (Rule::Allow, Rule::Ask));
        assert_eq!(r.preset(), None);
    }

    #[test]
    fn rules_are_kept_and_broken_ones_ask() {
        let mut r = Rules::from(Preset::DebugFreely);
        r.set(tool("write_memory"), Rule::Never);
        assert_eq!(Rules::load(&r.save()), r);
        r.set(tool("write_memory"), Rule::Ask);
        assert_eq!(r.preset(), Some(Preset::DebugFreely), "the same as its area is no rule of its own");
        assert_eq!(Rules::load(&Value::Null), Rules::default());
        let odd = Rules::load(&serde_json::json!({"areas": {"look": "allow", "run": "sometimes"}, "tools": {"step": 7, "fly": "allow"}}));
        assert_eq!((odd.area(Area::Look), odd.area(Area::Run), odd.of(tool("step")), odd.tools.len()), (Rule::Allow, Rule::Ask, Rule::Ask, 1));
    }
}
