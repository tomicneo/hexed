//! The dialogs that start a program or open a running one.
use super::{Debugger, Origin, Start};
use crate::{
    core::jobs::{self, Job},
    dbg::{self, FirstStop, Launch, Process, Trigger},
    re::image::Arch,
    ui::{
        anim,
        doc::{Action, Doc},
        panels::common::contains,
        settings::Settings,
        stage,
        theme::{self, *},
        widgets::*,
    },
};
use goblin::pe::{PE, export::ExportAddressTableEntry, section_table::IMAGE_SCN_MEM_EXECUTE};
use eframe::egui::{
    self, Align, Align2, Color32, Context, Event, Frame, Id, Key, Layout, Modal, Modifiers, Role, ScrollArea, Sense, Stroke, Ui, WidgetInfo, style::ScrollStyle, pos2, vec2,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

/// Bytes of a DLL that are read to find its functions.
const LARGEST: u64 = 512 << 20;
/// Height of a row in the lists.
const ROW: f32 = 30.0;
/// What the dialog for a start needs besides the part that can scroll: its margins, heading and buttons,
/// and some room around it.
const AROUND: f32 = 2.0 * 22.0 + 54.0 + 52.0 + 24.0;

pub struct Dialog {
    /// Which one was drawn last, and whether it is on its way out.
    open: Option<(bool, bool)>,
    /// Whether the program can run here, and for a DLL the functions that can be called.
    check: Option<(PathBuf, Option<Result<Option<Vec<String>>, String>>)>,
    check_job: Option<Job<Result<Option<Vec<String>>, String>>>,
    /// Typed to find the function of a DLL.
    function: String,
    /// The program has a `main` with a text.
    main: bool,
    /// Run the file as it is on the disk, although there are unsaved changes.
    plain: bool,
    /// Enter was pressed before the check was done.
    eager: bool,
    processes: Vec<Process>,
    listed: bool,
    list_job: Option<Job<Vec<Process>>>,
    picked: usize,
    /// Where the running programs come from. Tests put their own here.
    pub source: fn() -> Vec<Process>,
}

impl Default for Dialog {
    fn default() -> Self {
        Self { open: None, check: None, check_job: None, function: String::new(), main: false, plain: false, eager: false, processes: vec![], listed: false, list_job: None, picked: 0, source: dbg::processes }
    }
}

impl Dialog {
    pub(super) fn busy(&self) -> bool {
        self.check_job.is_some() || self.list_job.is_some()
    }
}

impl Debugger {
    /// List these programs in the attach dialog instead of the real ones.
    pub fn list_from(&mut self, source: fn() -> Vec<Process>) {
        self.state.dialog.source = source;
    }

    /// The dialog for a start offers to stop at `main`, and does so by itself the first time.
    pub fn offer_main(&mut self, settings: &Settings, there: bool) {
        self.state.dialog.main = there;
        if let Some(Start::Launch(l)) = self.start.as_mut().filter(|_| there)
            && !settings.launches.contains_key(&l.program)
        {
            l.first_stop = FirstStop::Main;
        }
    }

    /// Whether the program is to run with what is not saved.
    pub fn takes_changes(&self) -> bool {
        !self.state.dialog.plain
    }
}

fn function_id() -> Id {
    Id::unique("debug-function")
}
fn arguments_id() -> Id {
    Id::unique("debug-arguments")
}
fn folder_id() -> Id {
    Id::unique("debug-folder")
}
fn filter_id() -> Id {
    Id::unique("debug-process-filter")
}

/// Whether this computer can run and debug a program that starts with these bytes.
/// The error is a plain sentence.
pub fn can_run(head: &[u8]) -> Result<(), String> {
    let no = |s: &str| Err(s.to_string());
    let word = |at: usize| head.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let long = |at: usize| head.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if head.starts_with(b"\x7fELF") {
        return no("This is a Linux or Unix program (ELF). Windows cannot run it.");
    }
    if matches!(long(0), Some(0xFEED_FACE | 0xFEED_FACF | 0xBEBA_FECA)) {
        return no("This is a macOS program (Mach-O). Windows cannot run it.");
    }
    if !head.starts_with(b"MZ") {
        return no("This is not a Windows program, so there is nothing to run.");
    }
    let Some(nt) = long(0x3C).map(|n| n as usize).filter(|n| long(*n) == Some(0x4550)) else {
        return no("This is a DOS program or its headers are damaged. Windows cannot run it.");
    };
    match word(nt + 4) {
        Some(0x8664 | 0x14C) => {}
        Some(0xAA64) => return no("This program is built for ARM64. hexed can debug x64 and x86 programs."),
        Some(0x1C0 | 0x1C2 | 0x1C4) => return no("This program is built for ARM. hexed can debug x64 and x86 programs."),
        m => return no(&format!("This program is built for a processor hexed does not know (machine {:X}).", m.unwrap_or(0))),
    }
    if word(nt + 24 + 68) == Some(1) {
        return no("This is a driver or runs before Windows does. It cannot be started like a program.");
    }
    Ok(())
}

/// Whether a file that starts with these bytes is a DLL.
pub(super) fn is_library(head: &[u8]) -> bool {
    let nt = head.get(0x3C..0x40).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    head.starts_with(b"MZ") && nt.and_then(|n| head.get(n.checked_add(23)?)).is_some_and(|b| b & 0x20 != 0)
}

fn check(path: &Path) -> Result<Option<Vec<String>>, String> {
    let read = |most: u64| {
        let mut b = vec![];
        std::fs::File::open(path).and_then(|f| f.take(most).read_to_end(&mut b)).map(|_| b)
    };
    let head = read(1 << 16).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "This file is not on the disk any more.",
        _ => "The file could not be read. Another program may be using it.",
    })?;
    can_run(&head)?;
    if !is_library(&head) {
        return Ok(None);
    }
    let functions = read(LARGEST).map(|b| functions(&b)).unwrap_or_default();
    if functions.is_empty() {
        return Err("This is a DLL without functions that could be called. Start a program that loads it, or attach to one.".into());
    }
    Ok(Some(functions))
}

/// What a DLL offers to be called, by name, or `#` and its number.
fn functions(file: &[u8]) -> Vec<String> {
    let Ok(pe) = PE::parse(file) else { return vec![] };
    let Some(table) = &pe.export_data else { return vec![] };
    let code = |rva: u32| pe.sections.iter().any(|s| s.characteristics & IMAGE_SCN_MEM_EXECUTE != 0 && rva.wrapping_sub(s.virtual_address) < s.virtual_size);
    let mut names: Vec<_> = pe.exports.iter().filter(|e| e.reexport.is_none() && code(e.rva as u32)).filter_map(|e| Some(e.name?.to_string())).collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    let bare = table.export_address_table.iter().enumerate().filter(|(i, e)| matches!(e, ExportAddressTableEntry::ExportRVA(rva) if code(*rva)) && !table.export_ordinal_table.contains(&(*i as u16)));
    names.extend(bare.map(|(i, _)| format!("#{}", i as u32 + table.export_directory_table.ordinal_base)));
    names
}

enum Outcome {
    Stay,
    Close,
    Go(Origin),
}

/// The dialog that starts a program or picks one to attach to.
pub fn start(ctx: &Context, dbg: &mut Debugger, settings: &mut Settings, actions: &mut Vec<Action>) {
    let id = Id::unique("debug-start");
    let Some(mut what) = dbg.start.take() else {
        if dbg.state.dialog.open.take().is_some() {
            release(ctx);
        }
        anim::toggle(ctx, id, false, 0.0);
        return;
    };
    let launching = matches!(what, Start::Launch(_));
    let d = &mut dbg.state.dialog;
    let fresh = d.open.is_none_or(|o| o.0 != launching);
    if fresh {
        d.open = Some((launching, false));
        d.picked = 0;
        d.function.clear();
        d.plain = false;
        d.check = None;
        d.check_job = None;
        d.eager = false;
        if !launching && dbg::supported() {
            refresh(ctx, d);
        }
        // The keystroke that opened the dialog is not input for it.
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. })));
    }
    let closing = d.open.is_some_and(|o| o.1);
    let t = anim::open(ctx, id, !closing, if closing { 0.09 } else { 0.13 });
    if closing && t <= 0.0 {
        d.open = None;
        release(ctx);
        return;
    }
    let first = if launching { arguments_id() } else { filter_id() };
    if fresh || ctx.memory(|m| m.focused().is_none()) {
        ctx.memory_mut(|m| m.request_focus(first));
    }

    let area = Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(0.0, 8.0 * (1.0 - t))).fade_in(false).interactable(!closing);
    let frame = Frame::NONE.inner_margin(22.0).fill(fade(RAISED(), t)).stroke(Stroke::new(1.0, fade(LINE_STRONG(), t))).corner_radius(14.0).shadow(egui::Shadow {
        offset: [0, 14],
        blur: 44,
        spread: 0,
        color: fade(SHADOW(), t),
    });
    let width = 520.0f32.min(ctx.content_rect().width() - 80.0);
    let armed = dbg.breakpoints.iter().any(|b| b.enabled && matches!(b.trigger, Trigger::Execute | Trigger::ExecuteHardware));
    let unsaved = dbg.state.unsaved;
    // Whoever only looks at a program can start another without ending anything.
    let running = dbg.debugged();
    stage::scrim(ctx, t);
    let r = Modal::new(id).area(area).frame(frame).backdrop_color(Color32::TRANSPARENT).show(ctx, |ui| {
        ui.multiply_opacity(t);
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.visuals_mut().panel_fill = RAISED();
        match &mut what {
            Start::Launch(l) => launch(ui, l, &mut dbg.state.dialog, armed, unsaved, running),
            Start::Attach { filter } => attach(ui, filter, &mut dbg.state.dialog, running),
        }
    });
    sheet(ctx, &r, t);
    let asked = r.should_close();
    let mut out = r.inner;
    if closing {
        out = Outcome::Stay;
    } else if matches!(out, Outcome::Stay) && asked {
        out = Outcome::Close;
    }
    match out {
        Outcome::Stay => {}
        Outcome::Close => {
            dbg.state.dialog.open = Some((launching, true));
            release(ctx);
            ctx.request_repaint();
        }
        Outcome::Go(origin) => {
            actions.push(match origin {
                Origin::Launch(l) => {
                    settings.launches.insert(l.program.clone(), l.clone());
                    Action::Launch(l)
                }
                Origin::Attach(pid) => Action::Attach(pid),
                Origin::Look(pid) => Action::LookAt(pid),
            });
            dbg.state.dialog.open = None;
            release(ctx);
            return;
        }
    }
    dbg.start = Some(what);
}

fn release(ctx: &Context) {
    ctx.memory_mut(|m| {
        for id in [function_id(), arguments_id(), folder_id(), filter_id()] {
            m.surrender_focus(id);
        }
    });
}

fn heading(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    text_at(ui, r.left_center(), text, title(16.0), TEXT(), r.width());
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(egui::RichText::new(text).font(medium(12.0)).color(DIM()));
    ui.add_space(5.0);
}

/// An icon and a paragraph.
fn remark(ui: &mut Ui, glyph: &str, tint: Color32, text: &str, color: Color32) {
    let g = ui.painter().layout(text.into(), aside(12.5), color, ui.available_width() - 26.0);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y.max(18.0)), Sense::hover());
    ui.painter().text(pos2(r.left(), r.top() + 8.5), Align2::LEFT_CENTER, glyph, icon(16.0), tint);
    ui.painter().galley(pos2(r.left() + 26.0, r.top()), g, color);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// Cancel and the one that matters, on the right.
fn footer(ui: &mut Ui, go: &str, no: Option<&str>) -> (bool, bool) {
    let (yes, _, cancel) = choice(ui, go, None, no);
    (yes, cancel)
}

/// The same with another way beside the first one: its label, and what there is to know about it besides.
fn choice(ui: &mut Ui, go: &str, other: Option<(&str, Option<&str>)>, no: Option<&str>) -> (bool, bool, bool) {
    let (mut yes, mut also, mut cancel) = (false, false, false);
    ui.add_space(20.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        let r = ui.add_enabled_ui(no.is_none(), |ui| button(ui, go, Tone::Primary).clicked());
        yes = r.inner;
        if let Some(why) = no {
            r.response.on_hover_text(why);
        }
        if let Some((label, tip)) = other {
            let r = ui.add_enabled_ui(no.is_none(), |ui| {
                let b = button(ui, label, Tone::Quiet);
                tip.map_or(b.clone(), |t| b.on_hover_text(t)).clicked()
            });
            also = r.inner;
            if let Some(why) = no {
                r.response.on_hover_text(why);
            }
        }
        cancel = button(ui, "Cancel", Tone::Quiet).clicked();
    });
    (yes, also, cancel)
}

/// Enter, unless a button has the keyboard and takes it as a click.
fn enter(ui: &Ui, fields: &[Id]) -> bool {
    let free = ui.memory(|m| m.focused().is_none_or(|f| fields.contains(&f)));
    free && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
}

// ---------------------------------------------------------------- Launch

fn launch(ui: &mut Ui, l: &mut Launch, d: &mut Dialog, armed: bool, unsaved: bool, running: bool) -> Outcome {
    // Taken before the fields are drawn: they would drop the focus over it.
    let entered = enter(ui, &[function_id(), arguments_id(), folder_id()]) || std::mem::take(&mut d.eager);
    if d.check.as_ref().is_none_or(|c| c.0 != l.program) {
        d.check = Some((l.program.clone(), None));
        let path = l.program.clone();
        d.check_job = dbg::supported().then(|| Job::spawn(Doc::wake(ui.ctx()), move |_| check(&path)));
    }
    if let Some(r) = jobs::take(&mut d.check_job) {
        if let Ok(Some(all)) = &r {
            // What was called last time comes first in the arguments.
            let (name, rest) = l.arguments.split_once(' ').unwrap_or((&l.arguments, ""));
            if let Some(i) = all.iter().position(|f| f == name) {
                (d.picked, l.arguments) = (i, rest.into());
            }
            ui.memory_mut(|m| m.request_focus(function_id()));
        }
        d.check.as_mut().unwrap().1 = Some(r);
    }
    let verdict = d.check.as_ref().and_then(|c| c.1.clone());
    let ready = verdict.is_some();
    let (functions, wrong) = verdict.map_or((None, None), |v| v.map_or_else(|e| (None, Some(e)), |f| (f, None)));
    let problem = if dbg::supported() { wrong } else { Some("hexed can only debug programs on 64-bit Windows.".into()) };

    let name = l.program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    heading(ui, &format!("{} {name}", if problem.is_some() { "Cannot run" } else { "Run" }));
    let folder = l.program.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    text_at(ui, r.left_center(), &folder, theme::ui(12.0), FAINT(), r.width());
    resp.on_hover_text(l.program.display().to_string());
    ui.add_space(12.0);

    if let Some(why) = problem {
        remark(ui, ph::PROHIBIT, ERROR(), &why, TEXT());
        ui.add_space(20.0);
        let mut close = entered;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
            let r = button(ui, "Close", Tone::Quiet);
            close |= r.clicked();
        });
        return if close { Outcome::Close } else { Outcome::Stay };
    }

    // In a low window what is between the heading and the buttons scrolls.
    // That there is more has to show without the pointer over it.
    let height = ui.ctx().content_rect().height() - AROUND;
    let usual = ui.spacing().scroll;
    ui.spacing_mut().scroll = ScrollStyle { dormant_handle_opacity: 0.6, floating_allocated_width: 12.0, ..usual };
    let middle = ScrollArea::vertical().id_salt("debug-launch").max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().scroll = usual;
        remark(
            ui,
            ph::WARNING,
            WARN(),
            "This really runs the program, on this computer and with your rights. It can do anything you can. Run files you do not trust in a virtual machine.",
            mix(DIM(), TEXT(), 0.7),
        );
        let picked = functions.as_ref().map(|f| function(ui, f, d));
        label(ui, "Arguments");
        field(ui, arguments_id(), &mut l.arguments, "None", "", true, false);
        label(ui, "Working folder");
        let mut text = l.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default();
        let missing = l.folder.as_ref().is_some_and(|f| !f.is_absolute());
        if field(ui, folder_id(), &mut text, "The folder it is in", "", false, missing).changed() {
            l.folder = Some(text.trim()).filter(|t| !t.is_empty()).map(PathBuf::from);
        }
        label(ui, "Stop first");
        let library = picked.is_some();
        let stops = [(FirstStop::Entry, if library { "At the function" } else { "At its entry point" }), (FirstStop::Code, "At its first code"), (FirstStop::Loader, "Before any code"), (FirstStop::Never, "At breakpoints")];
        if !library && (d.main || l.first_stop == FirstStop::Main) {
            // Five of them have less room each.
            let stops = [(FirstStop::Main, "At main"), (FirstStop::Entry, "At its entry"), (FirstStop::Code, "At its first code"), (FirstStop::Loader, "Before any code"), (FirstStop::Never, "At breakpoints")];
            segmented(ui, "debug-first-stop", &stops, &mut l.first_stop);
        } else {
            segmented(ui, "debug-first-stop", &stops, &mut l.first_stop);
        }
        ui.add_space(7.0);
        // Always one line, so that choosing never moves what is below.
        let (say, color) = match l.first_stop {
            FirstStop::Entry if library => ("rundll32 loads the DLL and calls the function. The start code of the DLL runs before this stop.", FAINT()),
            FirstStop::Entry => ("TLS callbacks and the start code of its DLLs run before this stop.", FAINT()),
            FirstStop::Loader if library => ("Stops in rundll32, before it loads the DLL.", FAINT()),
            FirstStop::Loader => ("Stops once Windows has set the program up, before TLS callbacks and DLL code.", FAINT()),
            FirstStop::Code if library => ("Stops where the DLL starts itself, before the function is called.", FAINT()),
            FirstStop::Code => ("Stops at a TLS callback if there is one, or else at the entry point.", FAINT()),
            FirstStop::Main => ("Stops at the first line of main, once the runtime has set itself up.", FAINT()),
            FirstStop::Never if !armed => ("There are no breakpoints, so it runs freely until you pause it.", WARN()),
            FirstStop::Never => ("Runs freely until it reaches a breakpoint.", FAINT()),
        };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        text_at(ui, r.left_center(), say, theme::ui(12.0), color, r.width());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, say));
        ui.add_space(8.0);
        let hiding = ui.scope(|ui| switch(ui, "Hide the debugger from the program", &mut l.hide)).response.rect;
        ui.interact(hiding, ui.scope_id().with("hiding"), Sense::hover()).on_hover_text(HIDING);
        if unsaved {
            let mut on = !d.plain;
            switch(ui, "Run with my unsaved changes", &mut on);
            d.plain = !on;
        }
        // Tab can lead to something that is out of sight.
        if let Some(r) = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).filter(|r| r.gained_focus()) {
            r.scroll_to_me(None);
        }
        (picked, missing)
    });
    let (picked, missing) = middle.inner;

    let no = if missing {
        Some("The working folder has to be a full path")
    } else if !ready {
        Some("Checking the file")
    } else if picked == Some(None) {
        Some("The DLL has no function of this name")
    } else {
        None
    };
    let (yes, cancel) = footer(ui, if running { "End the current one and run" } else { "Run" }, no);
    if cancel {
        return Outcome::Close;
    }
    if no.is_none() && (yes || entered) {
        let mut l = l.clone();
        if let Some(Some(f)) = picked {
            l.arguments = format!("{f} {}", l.arguments).trim_end().into();
        }
        return Outcome::Go(Origin::Launch(l));
    }
    // Enter may come before the check is done. It counts once it is.
    d.eager = entered && !ready;
    Outcome::Stay
}

/// What "hide" does and what it cannot do.
const HIDING: &str = "Answers the usual questions as if there was no debugger, and notes in the log where each was asked. \
Not answered: how long something takes, system calls the program makes without ntdll, checks of ntdll's own code, and drivers. \
A thread that hides through such a system call crashes at any breakpoint.";

/// The function of a DLL to call. `None` if none has the name typed.
fn function(ui: &mut Ui, all: &[String], d: &mut Dialog) -> Option<String> {
    label(ui, &format!("Function to call, one of {}", all.len()));
    let was = d.function.clone();
    let step = steps(ui);
    if field(ui, function_id(), &mut d.function, "Part of its name", ph::MAGNIFYING_GLASS, true, false).changed() && was != d.function {
        d.picked = 0;
    }
    let q = d.function.trim().to_ascii_lowercase();
    let mut rows: Vec<&String> = all.iter().filter(|f| contains(f, &q)).collect();
    rows.sort_by_key(|f| !q.is_empty() && !f.to_ascii_lowercase().starts_with(&q));
    ui.add_space(6.0);
    let height = ((ui.ctx().content_rect().height() - 580.0) / ROW).floor().clamp(2.0, 6.0).min((all.len() as f32).max(1.0)) * ROW;
    list(ui, "functions", height, rows.len(), &mut d.picked, step, "No function matches", |ui, i, on| {
        let (r, resp) = row(ui, ROW, on);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, rows[i]));
        text_at(ui, pos2(r.left() + 10.0, r.center().y), rows[i], mono(12.0), TEXT(), r.width() - 20.0);
        if resp.clicked() {
            ui.memory_mut(|m| m.request_focus(function_id()));
        }
        resp.clicked()
    });
    rows.get(d.picked).map(|f| f.to_string())
}

/// How far the arrow keys go in a list, which work while something is typed.
fn steps(ui: &Ui) -> i64 {
    ui.input_mut(|i| [(Key::ArrowDown, 1i64), (Key::ArrowUp, -1), (Key::PageDown, 8), (Key::PageUp, -8)].into_iter().filter(|(k, _)| i.consume_key(Modifiers::NONE, *k)).map(|k| k.1).sum())
}

/// Rows to pick one from. `add` draws one, given whether it is picked, and returns whether it was clicked.
#[allow(clippy::too_many_arguments)]
fn list(ui: &mut Ui, name: &str, height: f32, count: usize, picked: &mut usize, step: i64, none: &str, mut add: impl FnMut(&mut Ui, usize, bool) -> bool) {
    *picked = (*picked as i64 + step).clamp(0, (count as i64 - 1).max(0)) as usize;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if count == 0 {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, none, medium(13.0), DIM());
        return;
    }
    let mut u = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    u.spacing_mut().item_spacing.y = 0.0;
    let key = Id::unique(("debug-start-list", name));
    let (top, seen): (f32, f32) = u.data(|d| d.get_temp(key)).unwrap_or((0.0, 0.0));
    let mut area = ScrollArea::vertical().id_salt(name).auto_shrink(false).min_scrolled_height(0.0);
    let y = *picked as f32 * ROW;
    // The first time too: what was picked last can be further down.
    if (step != 0 || seen == 0.0) && (y < top || y + ROW > top + seen) {
        area = area.vertical_scroll_offset(if y < top { y } else { (y + ROW - height).max(0.0) });
    }
    let out = area.show_rows(&mut u, ROW, count, |ui, range| {
        for i in range {
            if add(ui, i, i == *picked) {
                *picked = i;
            }
        }
    });
    u.data_mut(|m| m.insert_temp(key, (out.state.clamped_offset().y, out.inner_rect.height())));
}

// ---------------------------------------------------------------- Attach

fn refresh(ctx: &Context, d: &mut Dialog) {
    let source = d.source;
    d.list_job = Some(Job::spawn(Doc::wake(ctx), move |_| source()));
}

/// Processes that match, best first. Our own is not among them: it would freeze itself.
fn matching(all: &[Process], filter: &str) -> Vec<usize> {
    let q = filter.trim().to_ascii_lowercase();
    let me = std::process::id();
    let mut v: Vec<usize> = (0..all.len()).filter(|&i| all[i].pid != me && (contains(&all[i].name, &q) || contains(&all[i].title, &q) || (!q.is_empty() && all[i].pid.to_string().starts_with(&q)))).collect();
    // What has a window is what people look for; what cannot be opened comes last.
    v.sort_by_key(|&i| {
        let p = &all[i];
        let close = !q.is_empty() && p.name.to_ascii_lowercase().starts_with(&q);
        (p.pid.to_string() != q, p.path.as_os_str().is_empty() || wrong_arch(p).is_some(), !close, p.title.is_empty())
    });
    v
}

fn wrong_arch(p: &Process) -> Option<&'static str> {
    (p.arch != Arch::X64 && p.arch != Arch::X86 && !p.path.as_os_str().is_empty()).then_some("hexed can debug x64 and x86 programs, and this one is neither")
}

fn attach(ui: &mut Ui, filter: &mut String, d: &mut Dialog, running: bool) -> Outcome {
    if !dbg::supported() {
        heading(ui, "Open a running program");
        ui.add_space(12.0);
        remark(ui, ph::PROHIBIT, ERROR(), "hexed can only debug programs on 64-bit Windows.", TEXT());
        ui.add_space(20.0);
        let close = button(ui, "Close", Tone::Quiet).clicked() || enter(ui, &[filter_id()]);
        return if close { Outcome::Close } else { Outcome::Stay };
    }
    if let Some(p) = jobs::take(&mut d.list_job) {
        // Stay on the same program when the list is read again.
        let was = matching(&d.processes, filter).get(d.picked).map(|&i| d.processes[i].pid);
        d.processes = p;
        d.picked = was.and_then(|pid| matching(&d.processes, filter).iter().position(|&i| d.processes[i].pid == pid)).unwrap_or(0);
        d.listed = true;
    }
    let entered = enter(ui, &[filter_id()]);
    let step = steps(ui);
    ui.horizontal(|ui| {
        let w = ui.available_width();
        ui.allocate_ui(vec2(w - 40.0, 26.0), |ui| heading(ui, "Open a running program"));
        ui.add_space((ui.available_width() - 26.0).max(0.0));
        if d.list_job.is_some() {
            let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            ui.painter().text(r.center(), Align2::CENTER_CENTER, ph::ARROWS_CLOCKWISE, icon(15.0), LINE_STRONG());
        } else if icon_button(ui, ph::ARROWS_CLOCKWISE, "Read the list again", 26.0).clicked() {
            refresh(ui.ctx(), d);
        }
    });
    ui.add_space(12.0);
    if field(ui, filter_id(), filter, "Name, window title or process id", ph::MAGNIFYING_GLASS, false, false).changed() {
        d.picked = 0;
    }
    ui.add_space(8.0);
    let rows = matching(&d.processes, filter);
    let height = (ui.ctx().content_rect().height() - 352.0).clamp(120.0, 330.0);
    let height = (height / ROW).floor() * ROW;
    let mut go = None;
    let none = if !d.listed { "Looking for programs" } else if filter.trim().is_empty() { "No programs found" } else { "No program matches" };
    let all = &d.processes;
    list(ui, "processes", height, rows.len(), &mut d.picked, step, none, |ui, i, on| {
        let p = &all[rows[i]];
        let (r, resp) = row(ui, ROW, on);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{} {}", p.name, p.pid)));
        let y = r.center().y;
        let closed = p.path.as_os_str().is_empty();
        let usable = !closed && wrong_arch(p).is_none();
        let arch = if closed { "No access" } else { p.arch.label() };
        text_right(ui, pos2(r.right() - 10.0, y), arch, theme::ui(11.0), FAINT());
        let edge = text_right(ui, pos2(r.right() - 72.0, y), &p.pid.to_string(), mono(11.5), DIM()).min(r.right() - 112.0) - 12.0;
        let x = r.left() + 10.0;
        let x = text_at(ui, pos2(x, y), &p.name, theme::ui(12.5), if usable { TEXT() } else { FAINT() }, (edge - x) * if p.title.is_empty() { 1.0 } else { 0.6 }) + 12.0;
        text_at(ui, pos2(x, y), &p.title, theme::ui(11.5), FAINT(), edge - x);
        let tip = if closed { "Windows does not let hexed look into this one. Running hexed as administrator may help".into() } else { wrong_arch(p).map_or_else(|| p.path.display().to_string(), Into::into) };
        let resp = resp.on_hover_text(tip);
        if resp.clicked() {
            ui.memory_mut(|m| m.request_focus(filter_id()));
        }
        if resp.double_clicked() {
            go = Some(i);
        }
        resp.clicked()
    });

    ui.add_space(12.0);
    remark(ui, ph::EYE, FAINT(), "Look at it: reads its memory. It keeps running and does not notice a debugger.", DIM());
    ui.add_space(4.0);
    remark(ui, ph::PAUSE_CIRCLE, FAINT(), "Debug it: pauses it. If hexed closes without detaching, the program may end with it.", DIM());
    let picked = rows.get(d.picked).map(|&i| &d.processes[i]);
    let no = match picked {
        None => Some("Pick a program first"),
        Some(p) => wrong_arch(p),
    };
    // The line above says what it does.
    let tip = running.then_some("What is debugged now ends first");
    let (yes, look, cancel) = choice(ui, if running { "End the current one and debug it" } else { "Debug it" }, Some(("Look at it", tip)), no);
    if cancel {
        return Outcome::Close;
    }
    if look && let Some(p) = picked {
        return Outcome::Go(Origin::Look(p.pid));
    }
    if entered || yes {
        go = Some(d.picked);
    }
    match go.and_then(|i| rows.get(i)).map(|&i| &d.processes[i]) {
        Some(p) if wrong_arch(p).is_none() => Outcome::Go(Origin::Attach(p.pid)),
        _ => Outcome::Stay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pe(machine: u16, characteristics: u16, subsystem: u16) -> Vec<u8> {
        let mut b = vec![0; 0x200];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        b[0x96..0x98].copy_from_slice(&characteristics.to_le_bytes());
        b[0xDC..0xDE].copy_from_slice(&subsystem.to_le_bytes());
        b
    }

    #[test]
    fn says_what_cannot_run() {
        assert_eq!(can_run(&pe(0x8664, 0x22, 3)), Ok(()));
        assert_eq!(can_run(&pe(0x14C, 0x102, 2)), Ok(()));
        let why = |b: &[u8]| can_run(b).unwrap_err();
        assert_eq!(can_run(&pe(0x8664, 0x2022, 2)), Ok(()), "a DLL is a matter of its functions");
        assert!(why(&pe(0xAA64, 0x22, 3)).contains("ARM64"));
        assert!(why(&pe(0x8664, 0x22, 1)).contains("driver"));
        assert!(why(b"\x7fELF\x02\x01").contains("Linux"));
        assert!(why(b"MZ").contains("DOS"));
        assert!(why(b"").contains("not a Windows program"));
        assert!(why(&[0xCF, 0xFA, 0xED, 0xFE]).contains("macOS"));
    }

    #[test]
    fn processes_filter() {
        let p = |pid, name: &str, title: &str| Process { pid, name: name.into(), path: "C:/x".into(), title: title.into(), arch: Arch::X64 };
        let all = [p(12, "notepad.exe", "Untitled"), p(123, "game.exe", "My notes"), p(4, "System", ""), p(std::process::id(), "hexed.exe", "")];
        assert_eq!(matching(&all, ""), [0, 1, 2], "never offers itself");
        assert_eq!(matching(&all, "NOTE"), [0, 1]);
        assert_eq!(matching(&all, "12"), [0, 1]);
        assert_eq!(matching(&[p(9, "a.exe", ""), p(8, "b.exe", "Window")], ""), [1, 0]);
        assert_eq!(matching(&all, "123"), [1]);
        assert!(matching(&all, "zzz").is_empty());
    }
}
