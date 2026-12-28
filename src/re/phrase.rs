//! Text with links in it: what a reading, a story, a remark and the card are made of.
//! `ui/widgets.rs::phrase` draws it, `ui/look.rs::follow` turns a link into an action.
use crate::dbg::Spot;

#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    pub text: String,
    pub tone: Tone,
    pub link: Option<Link>,
    /// All of it, where `text` is only how it begins.
    pub all: Option<String>,
}

/// What a word is, from which the window picks its colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Plain,
    /// Connecting words, which step back.
    Quiet,
    Name,
    Number,
    /// Text found in the program.
    Text,
    /// What went wrong.
    Bad,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Link {
    /// An address of the running program.
    Address(u64),
    /// A place of this session, and the recorded step to look from.
    Spot(Spot, Option<u32>),
    Thread(u32),
    /// A call on the stack, 0 being the innermost.
    Call(usize),
    /// A command by its name in the table.
    Command(&'static str),
}

impl Word {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self { text: text.into(), tone, link: None, all: None }
    }
    /// With all of what it is the beginning of, if that is more.
    pub fn of(self, all: Option<String>) -> Self {
        Self { all: all.filter(|a| *a != self.text), ..self }
    }
    pub fn whole(&self) -> &str {
        self.all.as_deref().unwrap_or(&self.text)
    }
    pub fn to(self, link: Link) -> Self {
        Self { link: Some(link), ..self }
    }
}

/// So much of a text of the program is kept for whoever wants to see all of it.
pub const WHOLE: usize = 1000;

/// Without links, for logs, the clipboard and screen readers.
pub fn plain(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect()
}
