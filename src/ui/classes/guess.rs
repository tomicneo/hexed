//! What bytes that nobody has said anything about may be.
use crate::{
    core::jobs::Job,
    re::{heap, source::amend::New},
    ui::{app::App, debug::names},
};
use eframe::egui::Context;

#[derive(Clone, PartialEq, Debug)]
pub struct Hint {
    pub text: String,
    /// The type and name it suggests.
    pub ty: String,
    pub name: String,
    pub kind: names::Kind,
}

/// Every way to read these bytes, for the foot and the columns.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Readings {
    pub int: String,
    pub uint: String,
    pub float: Option<String>,
    pub double: Option<String>,
    pub text: Option<String>,
    pub pointer: Option<String>,
}

/// Hints by place and bytes. Not `names::Cache`, which is good for one stop only.
#[derive(Default)]
pub struct Cache {}

pub fn hint(_cache: &mut Cache, _eyes: &names::Eyes, _va: u64, _bytes: &[u8], _ptr: u8) -> Option<Hint> {
    None
}

pub fn readings(_cache: &mut Cache, _eyes: &names::Eyes, _va: u64, _bytes: &[u8], _ptr: u8) -> Readings {
    Readings::default()
}

/// What is known of the place itself.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Facts {
    /// By its table of functions.
    pub class: Option<String>,
    pub block: Option<heap::Block>,
    /// In words, such as "in game.exe .data".
    pub place: String,
}

pub fn facts(_app: &App, _va: u64) -> Option<Job<Facts>> {
    None
}

/// The fields of a class from how the code uses an object of it.
pub fn work_out(_app: &App, _class: &str, _at: u64) -> Result<Job<Vec<New>>, String> {
    Err("Not there yet".into())
}

/// Work out the fields of the class that is shown, and show what would be taken.
pub(super) fn ask(app: &mut App, ctx: &Context) {
    app.say(ctx, "Not there yet", true);
}
