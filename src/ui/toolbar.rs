//! The commands that are used most, below the title bar, and why one of them cannot be used now.
use super::{
    App, anim,
    chrome::{Offer, hit},
    commands::{self, Cmd, keys_for},
    debug,
    doc::{Action, Doc},
    panes::{Choice, Kind, View, zoom},
    moments, source,
    theme::{self, *},
    themes::Mark,
    widgets::*,
};
use crate::{dbg::Status, re::image::Arch};
use eframe::egui::{Align2, Color32, Id, Popup, Rect, Response, RichText, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};

pub const HEIGHT: f32 = debug::BAR;
const BUTTON: f32 = 28.0;
/// Between two groups.
const GAP: f32 = 17.0;
/// Room that the state of a program needs beside what is always there.
const ROOMY: f32 = 1150.0;
/// Between the edge and the buttons beside it.
const EDGE: f32 = 8.0;

const EMPTY: &str = "This file is empty";

/// An icon that keeps its place and explains itself, whether or not it can be used. A click on one that
/// cannot be used counts too, so that it can say why.
pub(super) fn tool(ui: &mut Ui, at: Rect, id: Id, glyph: &str, name: &str, keys: Option<Cmd>, state: Result<(), &str>, color: Color32) -> Response {
    let on = state.is_ok();
    let resp = ui.interact(at, id, if on { Sense::click() } else { Sense::CLICK });
    let t = if on { anim::hover(ui.ctx(), resp.id, resp.hovered() || resp.has_focus()) } else { 0.0 };
    // Buttons change state on every step, so they fade rather than flicker.
    let lit = anim::toggle(ui.ctx(), resp.id.with("on"), on, 0.12);
    ui.painter().rect_filled(at, 7.0, fade(HOVER(), t));
    let press = if resp.is_pointer_button_down_on() && on { 0.92 } else { 1.0 };
    ui.painter().text(at.center(), Align2::CENTER_CENTER, glyph, icon(16.0 * press), mix(mix(FAINT(), BG(), 0.45), mix(color, TEXT(), t), lit));
    if resp.has_focus() {
        world().focus(ui.painter(), at, false);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
    resp.on_hover_ui(|ui| {
        let keys = keys.map(keys_for).unwrap_or_default();
        ui.label(RichText::new(format!("{name}{}{keys}", if keys.is_empty() { "" } else { "  " })).color(TEXT()));
        if let Err(why) = state {
            ui.label(RichText::new(why).font(theme::ui(11.5)).color(DIM()));
        }
    })
}

/// The place at the right end. What is always there has it, so that it never moves.
fn outermost(rect: Rect) -> Rect {
    Rect::from_min_size(pos2(rect.right() - EDGE - BUTTON, rect.center().y - BUTTON / 2.0), vec2(BUTTON, BUTTON))
}

// ---------------------------------------------------------------- What can be done

pub fn is_pdb(d: &Doc) -> bool {
    d.buffer.view().slice(0..24).starts_with(b"Microsoft C/C++ MSF 7.00")
}

/// The program that lies beside a PDB and has its name.
fn program_of(d: &Doc) -> Option<std::path::PathBuf> {
    let path = d.buffer.path.as_ref().filter(|_| is_pdb(d))?;
    ["exe", "dll", "sys"].into_iter().map(|e| path.with_extension(e)).find(|p| p.is_file())
}

/// Why there is no code to show as C at the cursor.
fn no_code(d: &Doc) -> &'static str {
    match &d.image {
        _ if is_pdb(d) => "A PDB has names and types but no code. Open the program it belongs to",
        None => "This file is not a program, so there is no code to show as C",
        Some(i) if i.arch == Arch::Other => "Pseudocode does not know the processor of this program",
        Some(_) => "There is no code at the cursor to show as C",
    }
}

/// Whether a command that is about a file or the bytes in it has something to work with, or why not.
fn ready(app: &App, cmd: Cmd) -> Result<(), &'static str> {
    use Cmd::*;
    match cmd {
        ToggleDebugPanel | FocusDebugPanel if !app.debug.shows() => return Err(commands::NO_PROGRAM),
        EndCompare if app.pair().is_none() && app.docs.iter().all(|d| d.differs.is_empty()) => return Err("No files are being compared"),
        _ => {}
    }
    let Some(d) = app.doc() else {
        let without = commands::needs_program(cmd) || commands::all().iter().any(|d| d.cmd == cmd && d.global);
        let around = matches!(cmd, ToggleLeft | ToggleRight);
        return if without && !around || matches!(cmd, ToggleDebugPanel | FocusDebugPanel | EndCompare) { Ok(()) } else { Err("Open a file first") };
    };
    match cmd {
        NextTab | PrevTab if app.docs.len() < 2 => Err("Only one file is open"),
        Reload if d.live.is_some() => Err("This is the memory of a program and always up to date"),
        Reload if d.buffer.path.is_none() => Err("This file is not on the disk yet"),
        Columns(n) if n == app.settings.columns => Err("The bytes are shown that way already"),
        Back if d.disasm.light.back.is_empty() => Err("There is nothing to go back to"),
        Forward if d.disasm.light.forward.is_empty() => Err("There is nothing to go forward to"),
        Bookmark | CountFromHere | Nop | Rewrite | SelectAll | InvertBranch | ForceBranch | Signature | UniqueSignature | InterpretAs | Untype | Follow | FollowInTab | FollowBeside | Find | Goto if d.is_empty() => Err(EMPTY),
        Nop | Rewrite if d.insn_at(d.focus().start).is_none() => Err("There is no instruction here"),
        Pseudocode if !source::has_pseudocode(d) => Err(no_code(d)),
        // What else speaks against running a program is said where it is started.
        DebugRun if d.live.is_none() && (!app.debug.debugged() || app.elsewhere()) => match () {
            _ if is_pdb(d) => Err("A PDB cannot run. Open the program it belongs to"),
            _ if d.buffer.path.is_none() => Err("Save this file first. Only programs on disk can run"),
            _ if !matches!(&*d.buffer.view().slice(0..2), b"MZ") => Err("This is not a Windows program, so there is nothing to run"),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

/// What a button for something that is shown or not does. Its command alone would only ever bring up the pseudocode.
fn switch(cmd: Cmd, on: bool) -> Action {
    if cmd == Cmd::Pseudocode && on { Action::Toggle(View::Pseudo) } else { Action::Run(cmd) }
}

impl App {
    /// Says why a command cannot do anything, and what helps. Returns whether that is so.
    pub(super) fn refuse(&mut self, ctx: &eframe::egui::Context, cmd: Cmd) -> bool {
        let Err(why) = ready(self, cmd) else { return false };
        match self.doc().and_then(program_of).filter(|_| matches!(cmd, Cmd::Pseudocode | Cmd::DebugRun)) {
            Some(p) => self.offer(ctx, why, Some(Offer { label: "Open it", actions: vec![Action::Open(p)] })),
            None => self.say(ctx, why, true),
        }
        true
    }

    /// The same for the bar, where also what would only say that there is nothing to do is quiet.
    fn usable(&self, cmd: Cmd) -> Result<(), &'static str> {
        ready(self, cmd)?;
        let Some(d) = self.doc() else { return Ok(()) };
        match cmd {
            Cmd::Undo if !d.buffer.can_undo() => Err("Nothing to undo"),
            Cmd::Redo if !d.buffer.can_redo() => Err("Nothing to redo"),
            Cmd::Save if d.live.is_some() => Err("Edits here go straight into the program"),
            Cmd::Xrefs | Cmd::ToggleBreakpoint if d.va(d.focus().start).is_none() => Err("This needs an address inside a program"),
            _ => Ok(()),
        }
    }

    /// How much of the window the bar takes. `away` as for `toolbar`: then it is there also for whoever has put it
    /// away, as the controls of the debugger are.
    pub(super) fn toolbar_height(&self, away: bool) -> f32 {
        if (self.settings.toolbar || away) && !self.docs.is_empty() { HEIGHT } else { 0.0 }
    }

    /// What can be shown or not, with its button and whether it is there.
    fn views(&self) -> Vec<(Cmd, &'static str, &'static str, bool)> {
        use Cmd::*;
        let mut views = vec![
            (Pseudocode, ph::BRACKETS_CURLY, "Pseudocode", self.panes.is_open(View::Pseudo)),
            (ToggleLeft, ph::SIDEBAR_SIMPLE, "Side panel", self.is_shown(Kind::Side)),
            (ToggleDebugPanel, ph::SQUARE_SPLIT_VERTICAL, "Debugger panel", self.is_shown(Kind::Debug)),
            (ToggleRight, ph::SQUARE_SPLIT_HORIZONTAL, "Inspector and code", self.is_shown(Kind::Detail)),
        ];
        views.retain(|v| v.0 != ToggleDebugPanel || self.debug.shows());
        views
    }

    /// The one button that is there also when the toolbar is not, at the end of the controls of the debugger.
    /// Returns where they have to end.
    pub(super) fn layout_button(&mut self, ui: &mut Ui, rect: Rect, actions: &mut Vec<Action>) -> f32 {
        let at = outermost(rect);
        let button = tool(ui, at, Id::unique(("toolbar", "Layout")), ph::LAYOUT, "Layout", None, Ok(()), mix(DIM(), TEXT(), 0.4));
        actions.extend(self.layouts(ui, &button, &self.views()));
        ui.painter().hline(at.left() - GAP..=rect.right(), rect.bottom() - 0.5, Stroke::new(1.0, LINE()));
        ui.painter().vline(at.left() - GAP / 2.0, rect.center().y - 8.0..=rect.center().y + 8.0, Stroke::new(1.0, LINE_STRONG()));
        at.left() - GAP
    }

    /// `busy`: the controls of the debugger are in its place, and only its right end stays: as much of it as leaves
    /// them the room to say why the program stopped. Returns where that begins. `away`: the debugger has another
    /// program than the one in front, and the bar says what that one does.
    pub(super) fn toolbar(&mut self, ui: &mut Ui, rect: Rect, busy: bool, away: bool, actions: &mut Vec<Action>) -> f32 {
        use Cmd::*;
        let back = ui.interact(rect, Id::unique("toolbar"), Sense::CLICK);
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, LINE()));
        let y = rect.center().y;
        let mut put = |ui: &mut Ui, x: f32, cmd: Cmd, glyph: &str, name: &str, on: bool| {
            let at = Rect::from_min_size(pos2(x, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
            let color = if on { LINK() } else { mix(DIM(), TEXT(), 0.4) };
            let r = tool(ui, at, Id::unique(("toolbar", name)), glyph, name, Some(cmd), self.usable(cmd), color);
            // One that slid out over the others leaves as the button goes down, and the click must not bring it back.
            let was = r.id.with("was");
            if r.is_pointer_button_down_on() && r.ctx.input(|i| i.pointer.any_pressed()) {
                r.ctx.data_mut(|d| d.insert_temp(was, on));
            }
            let left = !on && r.ctx.data(|d| d.get_temp(was)).unwrap_or(false);
            if r.clicked() && !(left && cmd == Cmd::Pseudocode) {
                actions.push(switch(cmd, on));
            }
        };
        let line = |ui: &Ui, x: f32| ui.painter().vline(x + GAP / 2.0, y - 8.0..=y + 8.0, Stroke::new(1.0, LINE_STRONG()));

        let around = [(Back, ph::ARROW_LEFT, "Back"), (Forward, ph::ARROW_RIGHT, "Forward"), (Goto, ph::ARROW_BEND_DOWN_RIGHT, "Go to address"), (Find, ph::MAGNIFYING_GLASS, "Find")];

        // ---- From the right: what is shown. It is the same with a program and without one ----
        let views = self.views();
        let at = outermost(rect);
        let mut right = at.left();
        let layout = tool(ui, at, Id::unique(("toolbar", "Layout")), ph::LAYOUT, "Layout", None, Ok(()), mix(DIM(), TEXT(), 0.4));
        let wide = rect.width() >= ROOMY;
        let (switches, ways) = (views.len() as f32 * BUTTON, around.len() as f32 * BUTTON + GAP);
        let room = if busy { right - GAP - rect.left() - self.debug.state.wants } else { f32::INFINITY };
        if !busy || wide && room >= switches {
            right -= switches;
            for (i, (cmd, glyph, name, on)) in views.iter().enumerate() {
                put(ui, right + i as f32 * BUTTON, *cmd, glyph, name, *on);
            }
        }
        if wide && room >= switches + ways {
            right -= ways;
            for (i, (cmd, glyph, name)) in around.into_iter().enumerate() {
                put(ui, right + i as f32 * BUTTON, cmd, glyph, name, false);
            }
            line(ui, right + ways - GAP);
        }
        let picked = self.layouts(ui, &layout, &views);
        if busy {
            actions.extend(picked);
            line(ui, right - GAP);
            return right - GAP;
        }

        // ---- From the left, where the debugger has its own as well ----
        let mut x = rect.left() + 8.0;
        let whole = rect.width() > 860.0;
        let start = self.usable(DebugRun);
        let label = galley(ui, "Start debugging", medium(12.0), Color32::PLACEHOLDER, f32::INFINITY);
        let at = Rect::from_min_size(pos2(x, y - BUTTON / 2.0), vec2(if whole { label.size().x + 40.0 } else { BUTTON }, BUTTON));
        let name = "Start debugging";
        let r = if whole {
            let (r, t) = hit(ui, at, Id::unique("toolbar-start"), name);
            let color = if start.is_ok() { mix(TEXT(), LINK(), t) } else { mix(FAINT(), BG(), 0.3) };
            ui.painter().rect(at, 7.0, fade(HOVER(), if start.is_ok() { t } else { 0.0 }), Stroke::new(1.0, if start.is_ok() { mix(LINE_STRONG(), LINK(), 0.5 * t) } else { LINE() }), eframe::egui::StrokeKind::Inside);
            ui.painter().text(pos2(at.left() + 17.0, y), Align2::CENTER_CENTER, ph::PLAY, icon(13.0), color);
            ui.painter().galley_with_override_text_color(pos2(at.left() + 29.0, y - label.size().y / 2.0), label, color);
            r.on_hover_text(match start {
                Ok(()) => format!("Run this program under the debugger  {}", keys_for(DebugRun)),
                Err(why) => why.into(),
            })
        } else {
            tool(ui, at, Id::unique("toolbar-start"), ph::PLAY, name, Some(DebugRun), start, TEXT())
        };
        x = at.right() + 4.0;
        let mut run = r.clicked().then_some(DebugRun);

        // While files are compared the same button ends that.
        let compare = if self.pair().is_some() { (EndCompare, ph::GIT_DIFF, "Stop comparing") } else { (Compare, ph::GIT_DIFF, "Compare with another file") };
        let groups: [&[(Cmd, &str, &str)]; 4] = [
            &[(DebugAttach, ph::PLUGS_CONNECTED, "Open a running program"), (ToggleBreakpoint, ph::RECORD, "Toggle breakpoint")],
            &[(Save, ph::FLOPPY_DISK, "Save"), (Undo, ph::ARROW_COUNTER_CLOCKWISE, "Undo"), (Redo, ph::ARROW_CLOCKWISE, "Redo")],
            if wide { &[] } else { &around },
            &[(Xrefs, ph::GIT_BRANCH, "Find references to here"), (InterpretAs, ph::SHAPES, "Read as a type…"), (Bookmark, ph::BOOKMARK_SIMPLE, "Bookmark"), compare],
        ];
        // At least its mark has room, and the words get what the buttons leave.
        let other = if away { self.debug.view() } else { None };
        let end = right - GAP;
        if let Some(v) = &other {
            right -= BUTTON + GAP + if v.alive() { 0.0 } else { BUTTON };
        }
        for (n, group) in groups.into_iter().filter(|g| !g.is_empty()).enumerate() {
            // Those that find no room are in the palette, as everything is.
            if x + GAP + group.len() as f32 * BUTTON > right - GAP {
                break;
            }
            if n > 0 {
                line(ui, x);
                x += GAP;
            }
            for (cmd, glyph, name) in group {
                put(ui, x, *cmd, glyph, name, *cmd == EndCompare);
                x += BUTTON;
            }
        }
        if let Some(v) = other {
            line(ui, x);
            self.other(ui, Rect::from_x_y_ranges(x + GAP..=end, rect.y_range()), &v, actions);
        }
        // Without the setting it is only there for the other program, and goes with that.
        if self.settings.toolbar {
            Popup::context_menu(&back).show(|ui| {
                ui.set_width(200.0);
                if menu_item(ui, ph::EYE_SLASH, "Hide the toolbar", &keys_for(ToggleToolbar)) {
                    run = Some(ToggleToolbar);
                }
            });
        }
        actions.extend(run.map(Action::Run).into_iter().chain(picked));
        rect.right()
    }

    /// What the program does that the debugger has while another one is in front, as the way there. Once it has ended
    /// that can be put away.
    fn other(&self, ui: &mut Ui, rect: Rect, v: &crate::dbg::View, actions: &mut Vec<Action>) {
        let y = rect.center().y;
        let mut right = rect.right();
        if !v.alive() {
            right -= BUTTON;
            let at = Rect::from_min_size(pos2(right, y - BUTTON / 2.0), vec2(BUTTON, BUTTON));
            if tool(ui, at, Id::unique("toolbar-other-close"), ph::X, "Close the debugger", None, Ok(()), DIM()).clicked() {
                actions.push(Action::Run(Cmd::DebugStop));
            }
        }
        let name = v.program.file_name().unwrap_or_default().to_string_lossy();
        let (does, mood) = debug::describe(v, self.debug.state.attached());
        let does = match v.status {
            Status::Running if v.looks => "Only looked at".into(),
            Status::Exited(_) if self.debug.state.ended == Some(v.pid) => "Stopped by you".into(),
            _ => does,
        };
        let says = format!("{name}: {does}");
        let room = right - rect.left() - 30.0;
        let words = (room > 50.0).then(|| galley(ui, &says, medium(12.0), Color32::PLACEHOLDER, room));
        let at = Rect::from_min_size(pos2(rect.left(), y - BUTTON / 2.0), vec2(words.as_ref().map_or(BUTTON, |g| g.size().x + 30.0), BUTTON));
        let (r, t) = hit(ui, at, Id::unique("toolbar-other"), &format!("Show {says}"));
        ui.painter().rect_filled(at, 7.0, fade(HOVER(), t));
        let since = ui.input(|i| i.time) - moments::state(ui.ctx()).1;
        world().mark(ui.painter(), pos2(at.left() + 14.0, y), Mark::State(mood, since as f32));
        if let Some(g) = words {
            ui.painter().galley_with_override_text_color(pos2(at.left() + 24.0, y - g.size().y / 2.0), g, mix(DIM(), TEXT(), t));
        }
        if r.on_hover_text(format!("{says}\nClick to show it")).clicked() {
            actions.push(Action::ShowProgram);
        }
    }

    /// What is shown, and the layouts, below the button for both.
    fn layouts(&self, ui: &Ui, button: &Response, views: &[(Cmd, &'static str, &'static str, bool)]) -> Option<Action> {
        // Panels first, then single views.
        let mut rows: Vec<(Action, &str, String, bool)> = views.iter().map(|v| (switch(v.0, v.3), v.2, keys_for(v.0), v.3)).collect();
        rows.rotate_left(1);
        // Every view that can be closed can be opened here again.
        for view in [View::Disassembly, View::Source, View::Inspector] {
            let on = self.panes.is_open(view);
            rows.push((Action::Shown(view, !on), view.label(), String::new(), on));
        }
        let map = self.views.map;
        rows.push((Action::Shown(View::Map, !map), "File map", String::new(), map));
        zoom::steady(ui.ctx(), || {
            let shown = Popup::menu(button).show(|ui| {
                let switches: Vec<_> = rows.iter().map(|r| (r.1, r.2.as_str(), r.3)).collect();
                self.panes.choose(ui, &switches)
            });
            Some(match shown?.inner? {
                Choice::Switch(i) => rows[i].0.clone(),
                Choice::Do(d) => Action::Panes(d),
                Choice::Saved(name) => Action::Layout(name),
                Choice::Unsave(name) => Action::Unsave(name),
            })
        })
    }
}
