//! The objects that are open, and how each is found again.
use crate::{
    core::ask::Value,
    re::{know::Object, types::{Kind, Type}},
    ui::{
        app::App,
        doc::Doc,
        session::{self, Asking},
    },
};
use eframe::egui::Context;

/// An object as it is kept: written so that it is found again in the next run if that is possible, and
/// else with the process that it is in.
pub fn lasting(app: &App, doc: &Doc, at: &str) -> Result<Object, String> {
    let look = app.debug.look();
    let asking = Asking::new(doc, &look);
    let (mut text, mut ask) = asking.lasting(at.trim()).map_err(|e| e.text)?;
    // `lasting` leaves a bare number as it is, which in a module is the same place only in this run.
    if let Ok(va) = u64::from_str_radix(text.trim().trim_start_matches("0x"), 16) {
        let module = match look.now.filter(|_| doc.live.is_some()) {
            Some(v) => v.module_at(va).map(|m| (&m.name, m.base)),
            None => doc.image.as_ref().filter(|i| doc.live.is_none() && i.base > 0 && i.base <= va).map(|i| (&doc.name, i.base)),
        };
        let within = module.and_then(|(name, base)| asking.lasting(&format!("\"{name}\"+0x{:X}", va - base)).ok());
        if let Some((t, a)) = within.filter(|w| matches!(asking.value(&w.1), Ok(Value::Number { v, .. }) if v == va as u128)) {
            (text, ask) = (t, a);
        }
    }
    if let Ok(Value::Text(_)) = asking.value(&ask) {
        return Err("Type an address".into());
    }
    let pid = look.now.filter(|_| doc.live.is_some() && !session::lasts(&asking, &ask)).map(|v| v.pid);
    Ok(Object { at: text, pid, ..Default::default() })
}

/// The object at a place in a document, with its class if somebody has said so. As an address of the program
/// while that has the file, since the classes are about its memory then.
pub(super) fn here(app: &App, doc: &Doc, at: u64) -> Option<(String, String)> {
    let mark = doc.know.marks.innermost(at).filter(|m| matches!(&m.ty, Type::Named(n) if doc.know.types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)))));
    let start = mark.map_or(at, |m| m.range.start);
    let ty = mark.map_or(String::new(), |m| if let Type::Named(n) = &m.ty { n.to_string() } else { String::new() });
    Some((format!("0x{:X}", doc.va(start)?.wrapping_add(app.debug.look().on(doc).slide)), ty))
}

/// Once a frame.
pub(super) fn tend(_app: &mut App, _ctx: &Context) {}
