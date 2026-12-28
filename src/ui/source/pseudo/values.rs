//! What the variables of the text hold at a stop, where that is certain, and what the card says of a part.
use super::{super::{follow::Stop, values::{self, Card, Held, Part}}, Page};
use crate::{
    dbg::moment::Moment,
    re::{
        decompile::{Kept, Kind, Mark, Means, Storage},
        eval::Values as _,
        source::holds::{Holds, Thing},
        types::{Kind as Def, Type, parse, read},
    },
    ui::{app::App, doc::Doc, remark, widgets::plural},
};
use iced_x86::Register;

/// Lines before the arrow that are looked through for variables.
const ABOVE: u32 = 400;

/// The call that is shown, if it is in the function of a page.
#[derive(Clone, Copy)]
pub(super) struct There<'a> {
    doc: &'a Doc,
    m: &'a Moment,
    /// How far the program is from where the document has it.
    slide: u64,
    pub page: &'a Page,
    pub va: u64,
    /// The stack pointer when the function began.
    entry: Option<u64>,
}

impl<'a> There<'a> {
    pub fn new(app: &'a App, doc: &'a Doc, page: &'a Page, stop: &Stop) -> Option<Self> {
        let look = app.debug.look();
        let m = look.moment?;
        page.lines.line(stop.va)?;
        let ev = look.on(doc);
        let of = |r: Register| m.register(r);
        let (sp, bp) = if ev.bits() == 64 { (Register::RSP, Register::RBP) } else { (Register::ESP, Register::EBP) };
        let entry = remark::entered(&ev, page.function, stop.va, of(sp), of(bp));
        Some(Self { doc, m, slide: ev.slide, page, va: stop.va, entry })
    }

    /// A variable by its number, or why nobody can say what it holds.
    pub fn variable(&self, n: u32) -> Result<Thing, &'static str> {
        let p = &self.page.pseudo;
        let types = &self.doc.know.types;
        let v = p.variables.get(n as usize).ok_or(values::UNREAD)?;
        let ty = parse::expr(&v.ty, types).map_err(|_| "Its type is not known here")?;
        let at = match self.page.flow.kept(p, n, self.va)? {
            Kept::Register(r) => {
                let v = self.m.register(r).ok_or(values::UNREAD)?;
                let len = types.size_of(&ty).clamp(1, r.size() as u64) as usize;
                return Ok(Thing { ty, bytes: v.to_le_bytes()[..len].iter().map(|b| Some(*b)).collect(), at: None, bits: None });
            }
            Kept::Stack(by) => self.entry.ok_or("Where the stack of this call begins is not known here")?.wrapping_add(by as i64 as u64),
            Kept::Memory(va) => va.wrapping_add(self.slide),
        };
        let t = Thing::at(ty, at);
        let known = values::reading(self.doc, self.m, |h| (h.read)(at, &mut vec![0; types.size_of(&t.ty).clamp(1, 1 << 16) as usize]));
        known.then_some(t).ok_or("It leads to memory that cannot be read")
    }

    /// What a way such as `->pair[1].x` leads to.
    fn walk(&self, t: Thing, way: &str) -> Result<Thing, &'static str> {
        let step = |h: &Holds, mut t: Thing, p: Part| match p {
            Part::Name(n) => {
                // Through a pointer, as the compiler makes one of some arguments, and of references.
                while let Type::Pointer(_) = h.types.strip(&t.ty) {
                    t = h.index(&t, 0).ok_or("It leads to memory that cannot be read")?;
                }
                h.member(&t, n).ok_or("It has no such part")
            }
            Part::Index(i) => {
                let i = i.parse().ok().or_else(|| self.index(i)).ok_or("The index is not known here")?;
                h.index(&t, i as i128).ok_or("The index lies outside of the array")
            }
        };
        values::reading(self.doc, self.m, |h| values::parts(way).into_iter().try_fold(t, |t, p| step(h, t, p)))
    }

    /// The number that a name in the text holds.
    fn index(&self, name: &str) -> Option<u64> {
        let name = name.rsplit(')').next()?;
        let mut all = self.page.pseudo.variables.iter().enumerate().filter(|v| v.1.name == name);
        // Of two with the same name nobody knows which one is meant.
        let (n, _) = all.next().filter(|_| all.next().is_none())?;
        let t = self.variable(n as u32).ok()?;
        values::raw(self.doc, self.m, &t)
    }

    /// Each variable that the lines up to `line` name, behind the last of them that does.
    pub fn behind(&self, line: u32) -> Vec<(u32, String, String)> {
        let mut seen = vec![];
        let mut out = vec![];
        let last = self.page.lines.whole(line).end;
        for n in (line.saturating_sub(ABOVE).max(1)..last).rev() {
            for m in self.page.on(n) {
                let Means::Variable(v) = m.means else { continue };
                if m.kind == Kind::Type || seen.contains(&v) {
                    continue;
                }
                seen.push(v);
                if let Some(text) = self.variable(v).ok().and_then(|t| values::reading(self.doc, self.m, |h| values::both(h, self.doc, &t))) {
                    out.push((n, self.page.pseudo.variables[v as usize].name.clone(), text));
                }
            }
        }
        out
    }
}

/// The variable or global that a field belongs to, and the way from there, such as `->pair[1].x`.
fn way(page: &Page, m: &Mark) -> Option<(usize, String)> {
    let marks = &page.pseudo.marks;
    let last = marks.partition_point(|x| x.range.start < m.range.start);
    let mut at = last;
    let mut depth = 0;
    loop {
        let mark = &marks[at];
        match (depth, page.word(mark)) {
            (_, "]") => depth += 1,
            (1.., "[") => depth -= 1,
            (0, "." | "->") => {}
            (0, _) => match mark.means {
                Means::Variable(_) | Means::Global(_) => break,
                Means::Field(..) => {}
                _ => return None,
            },
            _ => {}
        }
        at = at.checked_sub(1)?;
    }
    let text = &page.pseudo.text[marks[at].range.end as usize..m.range.end as usize];
    Some((at, text.split_whitespace().collect()))
}

/// What there is to say about a part of the text. `there` is the call that is shown, if it is in here.
pub(super) fn card(app: &App, doc: &Doc, page: &Page, there: Option<There>, m: &Mark) -> Option<Card> {
    let types = &doc.know.types;
    let word = page.word(m).to_string();
    let runs = app.debug.view().is_some_and(|v| v.alive());
    match &m.means {
        Means::Variable(_) | Means::Field(..) => {
            let (base, way) = if let Means::Variable(_) = m.means { (page.pseudo.marks.iter().position(|x| x == m)?, String::new()) } else { way(page, m).unwrap_or((usize::MAX, String::new())) };
            let first = page.pseudo.marks.get(base);
            let (n, declared) = match first.map(|m| &m.means) {
                Some(Means::Variable(n)) => (Some(*n), Some(page.pseudo.variables[*n as usize].ty.clone())),
                _ => (None, None),
            };
            let written = declared.as_deref().and_then(|t| parse::expr(t, types).ok());
            let ty = written.as_ref().and_then(|t| values::through(types, t, &way));
            let mut card = Card { name: first.map_or(word, |f| format!("{}{way}", page.word(f))), ty: ty.as_ref().map(read::name).or(declared).unwrap_or_default(), shape: ty.as_ref().and_then(values::shape), ..Default::default() };
            if let Means::Field(ty, at) = &m.means {
                let field = parse::expr(ty, types).ok().and_then(|t| read::place(types, &t, 0, *at as u64));
                if card.ty.is_empty() && let Some(p) = &field {
                    (card.ty, card.shape) = (read::name(&p.ty), values::shape(&p.ty));
                }
                card.notes.push(format!("{ty}+{at:X}"));
            }
            let held = match (n, there) {
                (Some(n), Some(t)) => t.variable(n).and_then(|v| t.walk(v, &way)).map(|v| (v, t)),
                (None, _) => Err("It belongs to something without a name of its own, so there is no saying where it is"),
                _ if runs => Err("The program is not in this function at the place that is shown"),
                _ => Err("This function is not running"),
            };
            match held {
                Ok((v, t)) => {
                    let found = values::standing(doc, "", Held::at_stop(doc, t.m, v));
                    (card.value, card.to, card.at, card.held) = (found.value, found.to, found.at, found.held);
                }
                Err(why) => card.why = why.into(),
            }
            if let Some(v) = n.map(|n| &page.pseudo.variables[n as usize]) {
                // Of a field that says where what leads to it is, not the field itself.
                card.notes.extend(v.storage.as_ref().filter(|_| way.is_empty()).and_then(place));
                // It may have been moved since.
                if way.is_empty() && let Some((n, t)) = n.zip(there) && let Ok(Kept::Register(r)) = page.flow.kept(&page.pseudo, n, t.va) {
                    let now = format!("{r:?}").to_lowercase();
                    if !card.notes.last().is_some_and(|l| l.ends_with(&format!(" {now}"))) {
                        card.notes.push(format!("now in {now}"));
                    }
                }
                if v.guess {
                    card.notes.push("name and type are a guess".into());
                }
            }
            Some(card)
        }
        Means::Function(va) => {
            let guesses = doc.know.guesses.read().unwrap();
            let guess = guesses.proto(*va).map(String::from);
            let known = doc.know.sigs.get(va).map(|s| s.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", "));
            let value = if *va == page.function { page.head().map(|h| h.0) } else { guess.or(known.map(|k| format!("{word}({k})"))) };
            Some(Card { name: word, value: value.unwrap_or_default(), at: Some(*va), ..Default::default() })
        }
        Means::Global(va) => values::placed(doc, &word, *va).or_else(|| {
            let name = doc.image.as_ref().and_then(|i| i.name_at(*va)).map(String::from);
            Some(Card { name: word, value: name.unwrap_or_default(), at: Some(*va), ..Default::default() })
        }),
        Means::Constant(n) if !word.starts_with(['"', 'L', '\'']) => {
            let mut say = vec![n.to_string(), format!("{n:X}h")];
            say.retain(|s| *s != word);
            let letters: Vec<u8> = n.to_le_bytes().into_iter().take_while(|b| *b != 0).collect();
            if letters.len() > 1 && letters.iter().all(|b| b.is_ascii_graphic()) && n >> (8 * letters.len() as u32 % 64) == 0 {
                say.push(format!("'{}'", String::from_utf8_lossy(&letters)));
            }
            Some(Card { name: word, value: say.join("  "), ..Default::default() })
        }
        Means::Type(name) => {
            let def = types.get(name)?;
            let what = match &def.kind {
                Def::Struct(_) => "struct",
                Def::Union(_) => "union",
                Def::Enum { .. } => "enum",
                Def::Alias(_) => "another name",
            };
            Some(Card { name: name.clone(), value: format!("{what}, {}", plural(def.size as u64, "byte", "bytes")), shape: Some(name.clone()), ..Default::default() })
        }
        _ => None,
    }
}

/// Where a variable is kept, in words.
fn place(at: &Storage) -> Option<String> {
    Some(match at {
        Storage::Register(r, 0) => format!("comes in {}", r.to_lowercase()),
        Storage::Register(r, _) => format!("in {}", r.to_lowercase()),
        Storage::Stack(at) if *at < 0 => format!("on the stack, {:X} below the return address", at.unsigned_abs()),
        Storage::Stack(at) => format!("on the stack, {at:X} above the return address"),
        Storage::Memory(_) | Storage::Passing(..) => return None,
    })
}

/// The type that a part of the text is about, for its definition.
pub(super) fn definition(doc: &Doc, page: &Page, m: &Mark) -> Option<String> {
    let of = |t: &str| parse::expr(t, &doc.know.types).ok();
    match &m.means {
        Means::Type(name) => Some(name.clone()),
        Means::Field(ty, _) => Some(ty.clone()),
        Means::Variable(n) => values::shape(&of(&page.pseudo.variables[*n as usize].ty)?),
        _ => None,
    }.filter(|n| doc.know.types.get(n).is_some_and(|_| of(n).is_some_and(|t| matches!(t, Type::Named(_)))))
}
