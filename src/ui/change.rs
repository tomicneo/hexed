//! Changes that travel: from the program's memory into its file, and from a file that is not saved
//! into the program that starts.
use super::{
    app::App,
    chrome::Offer,
    commands::Cmd,
    doc::{Action, Doc},
    live,
    widgets::plural,
};
use crate::{
    core::{buffer::Buffer, diff, jobs::Token},
    dbg::{Module, Patch, Place},
    re::{evidence, image},
};
use eframe::egui::Context;
use std::{collections::BTreeMap, ops::Range, sync::Arc};

/// More than anyone types by hand.
const MOST: usize = 100_000;

/// What the user changed in the memory of a program, by address. It outlives the tab that shows the
/// memory, and the program too.
#[derive(Clone, Debug, Default)]
pub struct Edits {
    by: BTreeMap<u64, Edit>,
    /// Those of the program as it was seen last.
    pub modules: Arc<[Module]>,
}

/// A byte before it was changed, as the file was given it last, and as it is now.
#[derive(Clone, Copy, Debug)]
struct Edit {
    was: u8,
    kept: u8,
    is: u8,
}

impl Edits {
    /// Take in that a byte was changed, or changed back.
    pub fn note(&mut self, va: u64, was: u8, is: u8) {
        let e = self.by.entry(va).or_insert(Edit { was, kept: was, is });
        e.is = is;
        if [e.was, e.kept] == [is, is] {
            self.by.remove(&va);
        }
    }

    /// The modules with changes in them, and where those are.
    fn modules(&self) -> impl Iterator<Item = (&Module, Range<u64>)> {
        self.modules.iter().map(|m| (m, m.base..m.base + m.size)).filter(|m| self.by.range(m.1.clone()).next().is_some())
    }

    /// What no file was given yet, for each module that has some, and how many bytes that is.
    pub fn left(&self) -> Vec<(Edits, String, u64)> {
        let of = |(m, range): (&Module, Range<u64>)| {
            let by: BTreeMap<_, _> = self.by.range(range).filter(|e| e.1.is != e.1.kept).map(|e| (*e.0, *e.1)).collect();
            let n = by.len() as u64;
            (n > 0).then(|| (Edits { by, modules: [m.clone()].into() }, m.name.clone(), n))
        };
        self.modules().filter_map(of).collect()
    }
}

/// The open file that a module was loaded from.
fn file_of(files: &[Doc], m: &Module) -> Option<usize> {
    let loaded = |d: &Doc| d.live.is_none() && d.buffer.path.as_ref().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(m.path.as_os_str())) && d.image.as_ref().is_some_and(|i| m.build.is_none() || i.build == m.build);
    files.iter().position(loaded)
}

/// Put edits made in memory into the open files they belong to, each as one undo step. Returns the
/// index of each file changed, how many bytes, and the first place; nothing if there was nothing to keep. Either all
/// edits in open files are kept or, with a reason, none.
pub fn keep_in_file(edits: &mut Edits, files: &mut [Doc]) -> Result<Vec<(usize, u32, u64)>, String> {
    let mut plan = vec![];
    let mut done = vec![];
    for (m, range) in edits.modules() {
        let Some(i) = file_of(files, m) else { continue };
        let d = &files[i];
        let Some(image) = &d.image else { continue };
        let snap = d.buffer.view();
        let read = |rva: u64, out: &mut [u8]| evidence::bytes(image, snap, image.base.wrapping_add(rva), out);
        let mut moved = image::relocations(&read);
        moved.sort_unstable();
        let mut runs: Vec<(u64, Vec<u8>)> = vec![];
        let mut next = range.start;
        while let Some((&va, _)) = edits.by.range(next..range.end).next() {
            let rva = va - m.base;
            let field = moved[..moved.partition_point(|f| f.0 as u64 <= rva)].last().filter(|f| rva < f.0 as u64 + f.1 as u64);
            // The loader added to the whole number, so the whole number has to be brought back.
            let (from, size) = field.map_or((rva, 1), |f| (f.0 as u64, f.1 as usize));
            let at: Option<Vec<u64>> = (0..size as u64).map(|n| image.va_to_offset(image.base.wrapping_add(from + n))).collect();
            let Some(at) = at else {
                return Err(format!("{} has no bytes for {va:X}, because the program makes them while it runs. Nothing was kept", d.name));
            };
            let old: Vec<u8> = at.iter().map(|o| snap.byte(*o).unwrap_or(0)).collect();
            let mut new = old.clone();
            if field.is_some() {
                live::slide(&mut new, m.base.wrapping_sub(image.base));
            }
            for (b, va) in new.iter_mut().zip(m.base + from..) {
                let Some(e) = edits.by.get(&va) else { continue };
                if ![e.was, e.kept, e.is].contains(b) {
                    return Err(format!("{} has something else at {va:X} than the program had. Nothing was kept", d.name));
                }
                *b = e.is;
            }
            if field.is_some() {
                live::slide(&mut new, image.base.wrapping_sub(m.base));
            }
            for ((at, new), _) in at.into_iter().zip(new).zip(old).filter(|((_, new), old)| new != old) {
                match runs.last_mut() {
                    Some((from, run)) if *from + run.len() as u64 == at => run.push(new),
                    _ => runs.push((at, vec![new])),
                }
            }
            next = m.base + from + size as u64;
        }
        done.push(range);
        if !runs.is_empty() {
            plan.push((i, runs));
        }
    }
    edits.by.retain(|va, e| {
        if done.iter().any(|r| r.contains(va)) {
            e.kept = e.is;
        }
        [e.was, e.kept] != [e.is, e.is]
    });
    let kept = plan.into_iter().map(|(i, runs)| {
        let (mut n, first) = (0, runs[0].0);
        for (k, (at, bytes)) in runs.into_iter().enumerate() {
            n += bytes.len() as u32;
            files[i].write(at, &bytes, k > 0, 0.0);
        }
        (i, n, first)
    });
    Ok(kept.collect())
}

/// Unsaved changes, for a program that starts from the file as it is on disk, and why some are left
/// out. The bytes are those of the file: whoever writes them adds what the loader added.
/// Called for `Action::Launch`.
pub fn for_launch(doc: &Doc) -> (Vec<Patch>, Option<&'static str>) {
    let (Some(image), Some(path)) = (&doc.image, &doc.buffer.path) else { return (vec![], None) };
    // What was saved before counts as well, so only the disk can tell what is missing in it.
    let disk = match Buffer::open(path) {
        Ok(b) if !doc.buffer.changed_on_disk() => b,
        _ => return (vec![], Some("the file on disk is another one by now")),
    };
    let (disk, now) = (disk.view(), doc.buffer.view());
    // Behind the place where bytes were put in or taken out, everything is elsewhere.
    let shifted = disk.len() != now.len();
    let end = if shifted { now.in_place().min(disk.len()) } else { now.len() };
    let mut why = shifted.then_some("bytes were put in or taken out");
    let mut out: Vec<Patch> = vec![];
    let mut last = None;
    for r in diff::diff(disk, now, &Token::default()).into_iter().filter(|r| r.start < end) {
        let r = r.start..r.end.min(end);
        let (old, new, ours) = (disk.slice(r.clone()), now.slice(r.clone()), now.patched_mask(r.clone()));
        for (i, at) in r.enumerate().filter(|(i, _)| old[*i] != new[*i]) {
            // The disk has an edit that was taken back since, so it may lie elsewhere there.
            if shifted && !ours[i] {
                return (vec![], why);
            }
            let Some(rva) = image.offset_to_va(at).and_then(|va| va.checked_sub(image.base)) else {
                why = why.or(Some("they are in parts of the file that are not loaded"));
                continue;
            };
            // Behind the end of a section memory goes on elsewhere.
            if last.is_none_or(|(o, v)| (o + 1, v + 1) != (at, rva)) {
                if out.len() == MOST {
                    return (out, Some("there are too many"));
                }
                out.push(Patch { place: Place::Module(doc.name.to_lowercase(), rva), old: vec![], new: vec![] });
            }
            last = Some((at, rva));
            let patch = out.last_mut().unwrap();
            patch.old.push(old[i]);
            patch.new.push(new[i]);
        }
    }
    (out, why)
}

/// Save in the memory tab keeps the edits in the files.
pub fn run(app: &mut App, ctx: &Context, cmd: Cmd) -> bool {
    if cmd != Cmd::Save || app.doc().is_none_or(|d| d.live.is_none()) {
        return false;
    }
    // Typed since the last frame.
    app.flush_writes();
    if app.program.edits.modules().next().is_none() {
        return false;
    }
    let mut edits = std::mem::take(&mut app.program.edits);
    keep(app, ctx, &mut edits);
    app.program.edits = edits;
    true
}

/// Keep edits in the files that are open, and say how that went.
pub fn keep(app: &mut App, ctx: &Context, edits: &mut Edits) {
    let away: Vec<_> = edits.modules().filter(|m| file_of(&app.docs, m.0).is_none()).map(|m| m.0.name.clone()).collect();
    let away = if away.is_empty() { String::new() } else { format!("Open {} to keep what you changed there", away.join(" and ")) };
    match keep_in_file(edits, &mut app.docs) {
        Err(e) => app.say(ctx, e, true),
        Ok(kept) if kept.is_empty() => app.say(ctx, if away.is_empty() { "The file has these changes already".into() } else { away }, false),
        Ok(kept) => {
            let names: Vec<_> = kept.iter().map(|k| &*app.docs[k.0].name).collect();
            let text = format!("Kept {} in {}. {}", plural(kept.iter().map(|k| k.1 as u64).sum(), "byte", "bytes"), names.join(" and "), if away.is_empty() { "Not on disk yet".into() } else { away });
            // By its path, since tabs move while the message is up.
            let show = app.docs[kept[0].0].buffer.path.clone().map(|p| vec![Action::Open(p), Action::Select(kept[0].2..kept[0].2 + 1)]);
            app.offer(ctx, text, Some(Offer { label: "Show the file", actions: show.unwrap_or_default() }));
        }
    }
}

/// The program or its memory is gone. Say what was changed there and is in no file.
pub fn leave(app: &mut App, ctx: &Context) {
    for (edits, name, n) in std::mem::take(&mut app.program.edits).left() {
        let open = file_of(&app.docs, &edits.modules[0]).is_some();
        let text = format!("{} in {name} {} not kept", plural(n, "changed byte", "changed bytes"), if n == 1 { "was" } else { "were" });
        app.offer(ctx, text, open.then(|| Offer { label: "Keep in the file", actions: vec![Action::KeepEdits(edits)] }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::buffer::Buffer;

    /// What `for_launch` says about a small program, whose `.text` is at 1000 and 200 in the file.
    #[test]
    fn unsaved_changes_go_by_address() {
        let path = std::env::current_exe().unwrap();
        let mut d = Doc::new(1, Buffer::open(&path).unwrap(), 0.0);
        d.image = image::parse(&d.buffer.view().all()).map(Into::into);
        d.name = "Hexed.exe".into();
        assert_eq!(for_launch(&d), (vec![], None));
        let image = d.image.clone().unwrap();
        let text = image.sections.iter().find(|s| s.exec).unwrap().clone();
        let at = text.offset + 0x10;
        let old = d.buffer.view().slice(at..at + 2).into_owned();
        let new = vec![!old[0], !old[1]];
        d.write(at, &new, false, 0.0);
        let patch = Patch { place: Place::Module("hexed.exe".into(), text.va + 0x10 - image.base), old, new };
        assert_eq!(for_launch(&d), (vec![patch.clone()], None));
        // Bytes behind it leave it where it is, unlike bytes before it. Both are said.
        let shifted = Some("bytes were put in or taken out");
        d.buffer.insert(d.len(), &[1, 2, 3], false);
        assert_eq!(for_launch(&d), (vec![patch], shifted));
        d.buffer.insert(at - 1, &[1], false);
        assert_eq!(for_launch(&d), (vec![], shifted));
    }
}
