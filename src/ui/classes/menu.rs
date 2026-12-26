//! What can be done with a row and with a class, by the pointer.
//!
//! The menu of a row is the table of the keys once more, so that nothing is in only one of them.
use super::{
    edit,
    keys::{self, Do, Group, Keys, TABLE},
    model::{Act, Pane},
    rows::{CALL, Row, Shown},
};
use crate::{
    re::{
        source::amend::Yours,
        types::{Prim, Type, Types, emit::Lang},
    },
    ui::{
        commands::Cmd,
        debug::panel::{gap, item, menu},
        doc::Action,
        widgets::{ph, submenu},
    },
};
use eframe::egui::{Context, Id, Response, Ui};
use std::{borrow::Cow, sync::Arc};

/// A line of the table of keys.
type Line = (Do, &'static str, &'static str, Keys, Group);

const NONE_YET: &str = "There is no class yet. Name or type a field and one is made";

/// The addresses where the user stops the program already, from the last frame.
fn armed_id() -> Id {
    Id::unique("classes-armed")
}

pub(super) fn arm(ctx: &Context, all: Vec<u64>) {
    ctx.data_mut(|d| d.insert_temp(armed_id(), Arc::new(all)));
}

fn armed(ctx: &Context, row: &Row) -> bool {
    ctx.data(|d| d.get_temp::<Arc<Vec<u64>>>(armed_id())).is_some_and(|all| row.va.is_some_and(|va| all.contains(&va)))
}

/// The menu of a row. `hint` is what its bytes may be, if anybody can tell.
pub fn row(resp: &Response, row: &Row, s: &mut Pane, types: &Types, hint: Option<&str>) {
    if resp.secondary_clicked() && !s.selected.contains(&row.key) {
        // It is about the row that was pointed at.
        (s.focus, s.anchor) = (Some(row.key.clone()), Some(row.key.clone()));
        s.selected.clear();
    }
    let (ctx, armed) = (resp.ctx.clone(), armed(&resp.ctx, row));
    menu(resp, |ui| {
        ui.set_width(255.0);
        let one = |ui: &mut Ui, t: &Line, s: &mut Pane| {
            let Some(mut label) = called(t.0, t.1, row, s, types, armed).map(Cow::Borrowed) else { return };
            let mut why = refused(t.0, row, s, types);
            if t.0 == Do::Take && s.selected.len() < 2 {
                match hint {
                    // As long as it is, it would be cut there.
                    Some(h) => label = format!("Take {}{}", h.chars().take(24).collect::<String>(), if h.chars().count() > 24 { "…" } else { "" }).into(),
                    None => why = why.or(Some("Nobody can tell what these bytes are")),
                }
            }
            if item(ui, t.2, &label, &t.3.text(), why) {
                // The keyboard is with the menu, and what is done is about the row that has the focus.
                s.focus = Some(row.key.clone());
                edit::ask(&ctx, t.0);
            }
        };
        let (kinds, rest): (Vec<&Line>, Vec<&Line>) = TABLE.iter().filter(|t| !t.1.is_empty()).partition(|t| t.4 == Group::Type && !matches!(t.0, Do::Take | Do::Pointer));
        let mut before = None;
        for t in rest {
            if before.is_some_and(|b| b != t.4) {
                if before == Some(Group::Type) {
                    // All of them would make it higher than many windows are.
                    submenu(ui, ph::BRACKETS_CURLY, "Say what it is", |ui| {
                        ui.set_width(240.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        kinds.iter().for_each(|t| one(ui, t, s));
                    });
                }
                gap(ui);
            }
            before = Some(t.4);
            one(ui, t, s);
        }
    });
}

/// How it is called for this row. Nothing: it is of no use there.
fn called(what: Do, label: &'static str, row: &Row, s: &Pane, types: &Types, armed: bool) -> Option<&'static str> {
    let many = s.selected.len() > 1 && s.selected.contains(&row.key);
    let void = matches!(types.strip(&row.ty), Type::Pointer(t) if *types.strip(t) == Type::Prim(Prim::Void));
    let loose = matches!(row.what, Shown::Unknown | Shown::Gap);
    Some(match what {
        Do::Enter => match row.what {
            Shown::More(_) => "Show more of them",
            Shown::Call => "Go to the code",
            _ if !row.opens(types) => return None,
            _ if s.open.contains(&row.key) => "Fold",
            _ => label,
        },
        Do::Type => "Look for a type",
        Do::Open if row.what == Shown::Call => return None,
        Do::Open if matches!(row.what, Shown::Group | Shown::Base | Shown::Again) => "Open it by itself",
        Do::Open if !loose && !matches!(types.strip(&row.ty), Type::Pointer(_)) => return None,
        Do::Pointer if void && !many => "Make a class for what it points to",
        Do::Take if !loose && !many => return None,
        Do::Take if many => "Take all hints",
        Do::Hex if !loose => "Unknown again, by its bytes",
        Do::Hex if !many => "Show fewer bytes in a row",
        Do::Stop if armed => "No longer stop when it changes",
        Do::Name if row.locked == Some(CALL) => "Name the function",
        Do::Name if row.name.is_empty() || loose => label,
        Do::Name => "Rename it",
        _ => label,
    })
}

/// Why it cannot be done with this row.
fn refused(what: Do, row: &Row, s: &Pane, types: &Types) -> Option<&'static str> {
    let nothing = matches!(row.what, Shown::More(_) | Shown::Full);
    match what {
        Do::Name if s.selected.len() > 1 && s.selected.contains(&row.key) => Some("Only one field can get a name. Choose one"),
        Do::Name if row.locked == Some(CALL) => row.va.is_none().then_some("There is nothing there"),
        Do::Hex if row.what == Shown::Unknown => None,
        Do::Name | Do::Comment | Do::Type | Do::Int | Do::Unsigned | Do::Float | Do::Pointer | Do::Text | Do::Bool | Do::Vector | Do::Hex | Do::Array | Do::Take | Do::Unknown | Do::Remove | Do::Insert => {
            let no_class = matches!(what, Do::Remove | Do::Insert) && row.class.is_empty();
            keys::locked(row).or(no_class.then_some(NONE_YET)).or((what == Do::Unknown && row.what == Shown::Unknown).then_some("Nobody has said anything about it"))
        }
        Do::Grow => row.locked,
        Do::Paste => keys::locked(row),
        Do::Value => match row.what {
            Shown::Gap => Some("There is nothing in the padding"),
            Shown::Group | Shown::Base => Some("Change its fields one by one"),
            Shown::Table => Some("The table belongs to its virtual functions"),
            Shown::Again => Some("It is open above already"),
            _ if nothing => Some("There is nothing to change here"),
            _ => row.va.is_none().then_some("There is nothing there"),
        },
        Do::Open | Do::WhoWrites | Do::WhoUses | Do::Stop => (nothing || row.va.is_none()).then_some("There is nothing there"),
        Do::Duplicate | Do::Declaration => row.class.is_empty().then_some(NONE_YET),
        Do::Enter if row.what == Shown::Call => row.va.is_none().then_some("There is nothing there"),
        _ => None,
    }
    .or((what == Do::Open && types.ptr() as u32 != row.at.len && matches!(row.what, Shown::Unknown | Shown::Gap)).then_some("It is no pointer"))
}

/// What is in the menu of the class that is shown.
pub fn class(ui: &mut Ui, class: &str, s: &mut Pane, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    let ask = |what| edit::ask(&ctx, what);
    let own: Option<&Yours> = s.yours.as_ref().map(|y| &*y.1);
    let found = own.and_then(|y| y.class(class).ok());
    let none = class.is_empty().then_some(NONE_YET);
    // What is known from a PDB or from Windows stays as it is.
    let theirs = none.or(found.is_none().then_some("Copy it to your types first")).or(found.as_ref().and_then(|c| c.locked));
    if item(ui, ph::PLUS, "New class", "", None) {
        actions.push(Action::Run(Cmd::NewClass));
    }
    if item(ui, ph::TAG, "Rename the class", "", theirs) {
        ask(Do::RenameClass);
    }
    if item(ui, ph::COPY_SIMPLE, "Duplicate", &keys::text(Do::Duplicate), none.or(found.is_none().then_some("Copy it to your types first"))) {
        actions.push(Action::Class(Act::Duplicate(class.into())));
    }
    if item(ui, ph::TRASH, "Remove the class", "", none.or(found.is_none().then_some("It is not one of your types"))) {
        actions.push(Action::Class(Act::RemoveClass(class.into())));
    }
    if item(ui, ph::ARROWS_OUT_LINE_VERTICAL, "Size…", "", theirs) {
        ask(Do::Size);
    }
    gap(ui);
    if item(ui, ph::MAGIC_WAND, "Work out its fields", "", none.or(s.focus.is_none().then_some("Choose a field in Classes first"))) {
        actions.push(Action::Run(Cmd::WorkOutFields));
    }
    if item(ui, ph::MAGNIFYING_GLASS, "Find objects like it", "", None) {
        ask(Do::Alike);
    }
    if item(ui, ph::FILE_CODE, "Show the text", &keys::text(Do::Declaration), none) {
        actions.push(Action::Class(Act::Show(class.into())));
    }
    gap(ui);
    match none {
        Some(_) => _ = item(ui, ph::COPY, "Copy as", "", none),
        None => submenu(ui, ph::COPY, "Copy as", |ui| {
            ui.set_width(160.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (lang, name) in [(Lang::C, "C"), (Lang::Cpp, "C++"), (Lang::Rust, "Rust"), (Lang::CSharp, "C#")] {
                if item(ui, ph::CODE, name, "", None) {
                    ask(Do::CopyAs(lang));
                }
            }
        }),
    }
    if item(ui, ph::EXPORT, "Export…", "", None) {
        actions.push(Action::Run(Cmd::ExportClasses));
    }
    if item(ui, ph::DOWNLOAD_SIMPLE, "Import from ReClass…", "", None) {
        actions.push(Action::Run(Cmd::ImportClasses));
    }
    if !class.is_empty() && found.is_none() && item(ui, ph::ARROW_SQUARE_OUT, "Copy to your types", "", None) {
        ask(Do::Adopt);
    }
}
