//! Which regex matches in a part of the document are the ones the whole of it would give.
//!
//! A regex engine takes the end of its input for the end of the file: greedy matches stop there,
//! `$` holds there, and what needs more to match does not. This tells such results from real ones.
use regex_automata::{
    Input,
    hybrid::dfa::{Cache, DFA},
    meta,
    nfa::thompson,
    util::syntax,
};
use regex_syntax::hir::{Hir, HirKind, Look, Repetition};

pub struct Edge {
    /// The regex itself, to step through by hand.
    dfa: Option<DFA>,
    /// Matches from wherever an attempt began that could go on past the end of the data.
    open: Option<meta::Regex>,
}

impl Edge {
    /// `None` when no match is longer than `reach` bytes, so that reading as far past the start of
    /// a match is always enough.
    pub fn new(re: &regex::bytes::Regex, reach: usize) -> Option<Self> {
        let config = syntax::Config::new().utf8(false);
        let hir = syntax::parse_with(re.as_str(), &config).ok();
        if hir.as_ref().is_some_and(|h| h.properties().maximum_len().is_some_and(|n| n <= reach)) {
            return None;
        }
        let bytes = thompson::Config::new().utf8(false);
        let dfa = DFA::builder().syntax(config).thompson(bytes).build(re.as_str()).ok();
        let open = hir.and_then(|h| {
            let at_end = Hir::concat(vec![unfinished(&h), Hir::look(Look::End)]);
            meta::Builder::new().configure(meta::Config::new().utf8_empty(false)).build_from_hir(&at_end).ok()
        });
        Some(Self { dfa, open })
    }

    /// Call `hit` with the non-empty matches that start in `at..end` and that no data after `hay`
    /// could change. Returns where the first attempt starts that it could, at most `end`.
    pub fn find(&self, re: &regex::bytes::Regex, hay: &[u8], mut at: usize, end: usize, mut hit: impl FnMut(usize, usize) -> bool) -> usize {
        let mut cache = None;
        let mut open = self.first_open(hay, at);
        while at < end
            && let Some(m) = re.find_at(hay, at).filter(|m| m.start() < end)
        {
            // Finding open attempts takes a pass over the data, so after a match that settles
            // one, do not look for the next until something depends on it.
            if m.start() >= open && !self.settled(&mut cache, hay, at) {
                if open < at {
                    open = self.first_open(hay, at);
                }
                if m.start() >= open {
                    return open;
                }
            }
            if !m.is_empty() && !hit(m.start(), m.len()) {
                return m.end().min(end);
            }
            at = m.end() + m.is_empty() as usize;
        }
        if at >= end {
            return end;
        }
        if open < at { self.first_open(hay, at) } else { open }.min(end)
    }

    /// Where the first attempt starts, not before `at`, that is still going at the end of `hay`.
    fn first_open(&self, hay: &[u8], at: usize) -> usize {
        let Some(open) = &self.open else { return at };
        open.find(Input::new(hay).range(at..)).map_or(at, |m| m.start())
    }

    /// Does a search from `at` come to its result before the end of `hay`?
    fn settled(&self, cache: &mut Option<Cache>, hay: &[u8], at: usize) -> bool {
        let Some(dfa) = &self.dfa else { return false };
        let cache = cache.get_or_insert_with(|| dfa.create_cache());
        let Ok(mut state) = dfa.start_state_forward(cache, &Input::new(hay).range(at..)) else { return false };
        for &b in &hay[at..] {
            match dfa.next_state(cache, state, b) {
                Ok(s) if s.is_dead() => return true,
                Ok(s) if !s.is_quit() => state = s,
                _ => return false,
            }
        }
        false
    }
}

/// A regex for all that can come before a point inside a match of `h`, its end excluded. It ignores
/// assertions, so it may find too much, never too little.
fn unfinished(h: &Hir) -> Hir {
    let one = |b: u8| Hir::literal(vec![b]);
    match h.kind() {
        HirKind::Empty | HirKind::Look(_) | HirKind::Class(_) => Hir::empty(),
        HirKind::Literal(l) => l.0.iter().rev().skip(1).fold(Hir::empty(), |rest, &b| optional(Hir::concat(vec![one(b), rest]))),
        HirKind::Repetition(r) if r.max == Some(0) => Hir::empty(),
        HirKind::Repetition(r) => Hir::concat(vec![
            Hir::repetition(Repetition { min: 0, max: r.max.map(|n| n - 1), greedy: true, sub: Box::new(plain(&r.sub)) }),
            unfinished(&r.sub),
        ]),
        HirKind::Capture(c) => unfinished(&c.sub),
        HirKind::Concat(subs) => {
            let (last, before) = subs.split_last().unwrap();
            before.iter().rev().fold(unfinished(last), |rest, h| Hir::alternation(vec![Hir::concat(vec![plain(h), rest]), unfinished(h)]))
        }
        HirKind::Alternation(subs) => Hir::alternation(subs.iter().map(unfinished).collect()),
    }
}

fn optional(sub: Hir) -> Hir {
    Hir::repetition(Repetition { min: 0, max: Some(1), greedy: true, sub: Box::new(sub) })
}

/// `h` without assertions and groups.
fn plain(h: &Hir) -> Hir {
    match h.kind() {
        HirKind::Look(_) => Hir::empty(),
        HirKind::Repetition(r) => Hir::repetition(r.with(plain(&r.sub))),
        HirKind::Capture(c) => plain(&c.sub),
        HirKind::Concat(subs) => Hir::concat(subs.iter().map(plain).collect()),
        HirKind::Alternation(subs) => Hir::alternation(subs.iter().map(plain).collect()),
        _ => h.clone(),
    }
}
