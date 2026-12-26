//! What the draw functions get besides the document: the program, as one moment of it, and all it
//! has told so far. `Debugger::look` and `Debugger::split` make one, the app hands it around.
use super::{
    commands::{self, Hands},
    debug::Space,
    doc::{Action, Doc},
    learn, moment as past,
};
use crate::{
    dbg::{Command, Module, Status, View, journal::Journal, moment::{Moment, When}, recording::Recording, story::Story},
    re::{evidence::Evidence, phrase::Link, seen::Store},
};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    /// No program is being debugged.
    #[default]
    None,
    Ended,
    /// Starting counts as running.
    Running,
    Stopped,
}

impl Phase {
    pub fn of(now: Option<&View>) -> Self {
        match now.map(|v| &v.status) {
            None => Phase::None,
            Some(Status::Stopped(_)) => Phase::Stopped,
            Some(Status::Starting | Status::Running) => Phase::Running,
            Some(_) => Phase::Ended,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub phase: Phase,
    /// What is being looked at: the last stop, or an earlier one. Stays while the program runs on. Without the
    /// debugger it is the newest view, which has no registers.
    pub moment: Option<&'a Moment>,
    /// The newest view, whatever moment is being looked at.
    pub now: Option<&'a Arc<View>>,
    pub journal: &'a Journal,
    pub recording: Option<&'a Recording>,
    pub store: &'a Store,
    /// Why it stopped, if there is more to say than the reason.
    pub story: Option<&'a Story>,
    /// Earlier stops, and what is followed through the recording.
    pub past: &'a past::State,
    /// Whether anything is being learned, and in which round.
    pub learn: &'a learn::State,
    pub hands: Hands,
}

static NO_PAST: LazyLock<past::State> = LazyLock::new(past::State::default);
static NO_ROUND: LazyLock<learn::State> = LazyLock::new(learn::State::default);
static NO_JOURNAL: LazyLock<Journal> = LazyLock::new(Journal::default);
static NO_STORE: LazyLock<Store> = LazyLock::new(Store::default);

impl<'a> Look<'a> {
    /// Without a program, and with nothing ever seen. For tests and benchmarks.
    pub fn empty() -> Look<'static> {
        Look { phase: Phase::None, moment: None, now: None, journal: &NO_JOURNAL, recording: None, store: &NO_STORE, story: None, past: &NO_PAST, learn: &NO_ROUND, hands: commands::hands() }
    }

    /// Whether the program is there but only looked at, so that nothing can stop it.
    pub fn looks(&self) -> bool {
        self.now.is_some_and(|v| v.alive() && v.looks)
    }

    /// The same with a document of that program in front, or with nothing in front.
    pub fn looks_here(&self, doc: Option<&'a Doc>) -> bool {
        self.looks() && doc.is_none_or(|d| d.live.is_some() || !self.on(d).modules.is_empty())
    }

    /// The same about the addresses of one document.
    pub fn on(&self, doc: &'a Doc) -> Evidence<'a> {
        // A program that has yet to stop has no moment, but its modules are known.
        let modules: &[Module] = self.moment.map(|m| &m.view).or(self.now).map_or(&[], |v| &v.modules);
        let image = doc.image.as_ref();
        // Memory has the program's own addresses, a file those it would like to have.
        let space = Space::of(doc, doc.live.as_ref().map(|_| doc.id));
        let loaded = space.and_then(|s| modules.iter().find(|m| s.is(m))).zip(image);
        let there = doc.live.is_some() || loaded.is_some();
        Evidence {
            know: &doc.know,
            image,
            snap: doc.buffer.view(),
            slide: loaded.map_or(0, |(m, i)| m.base.wrapping_sub(i.base)),
            moment: self.moment.filter(|_| there),
            modules: if there { modules } else { &[] },
            journal: self.journal,
            recording: self.recording,
            store: self.store,
        }
    }
}

/// What clicking a word does. Called wherever `widgets::phrase` returns one.
pub fn follow(link: &Link) -> Action {
    match *link {
        Link::Address(va) => Action::GotoAddress(va),
        Link::Spot(at, step) => Action::GotoSpot(at, step.map(When::Step)),
        Link::Thread(id) => Action::Debug(Command::SelectThread(id)),
        Link::Call(n) => Action::PickCall(n),
        Link::Command(name) => commands::named(name).map_or_else(|| Action::Error(format!("{name} is not possible here")), Action::Run),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::buffer::Buffer,
        re::image::{Arch, Image},
    };

    #[test]
    fn addresses_of_a_file_are_found_in_the_program() {
        let mut d = Doc::new(1, Buffer::from_vec(vec![0; 16]), 0.0);
        d.name = "Demo.exe".into();
        d.image = Some(Arc::new(Image::live(Arch::X64, 0x40_0000, None, vec![], vec![])));
        assert_eq!(Look::empty().on(&d).slide, 0);
        let modules = [Module { name: "demo.exe".into(), base: 0x70_0000, size: 0x1000, ..Default::default() }];
        let m = Moment::now(Arc::new(View { modules: modules.into(), ..Default::default() }), Arc::new(()));
        let look = Look { moment: Some(&m), ..Look::empty() };
        assert_eq!(look.on(&d).slide, 0x30_0000);
        // Also before its first stop.
        assert_eq!(Look { now: Some(&m.view), ..Look::empty() }.on(&d).slide, 0x30_0000);
        d.name = "other.exe".into();
        assert_eq!(look.on(&d).slide, 0);
    }
}
