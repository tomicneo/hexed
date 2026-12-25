//! Piece-table byte buffer with undo and cheap immutable snapshots.
use super::lazy::Lazy;
use std::{
    borrow::Cow,
    fs, io,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

/// Files up to this size are read into memory so the file on disk is never locked.
const IN_MEMORY_LIMIT: u64 = if cfg!(test) { 64 << 10 } else { 256 << 20 };

/// How often to retry replacing a file, 50 ms apart.
const RETRIES: usize = if cfg!(test) { 3 } else { 40 };

enum Source {
    Mem(Vec<u8>),
    Map(memmap2::Mmap),
    /// Fetched as it is looked at. See `Buffer::live`.
    Lazy(Lazy),
}

impl Source {
    fn len(&self) -> usize {
        match self {
            Source::Mem(v) => v.len(),
            Source::Map(m) => m.len(),
            Source::Lazy(l) => l.len(),
        }
    }
    fn get(&self, r: Range<usize>) -> &[u8] {
        match self {
            Source::Mem(v) => &v[r],
            Source::Map(m) => &m[r],
            Source::Lazy(l) => l.get(r),
        }
    }
}

/// Appended data is grouped into blocks of this size. An edit made while a snapshot is
/// held copies the last block at most, however much has been added before.
const ADD_BLOCK: usize = if cfg!(test) { 64 } else { 64 << 10 };

/// Most pieces a leaf may hold. Edits move pieces within one leaf and adjust the leaves
/// after it, so this balances the two. Like the other limits it is small in tests, to be
/// reached all the time.
const LEAF: usize = if cfg!(test) { 8 } else { 256 };
/// One more than half, so a leaf that just overflowed becomes two and not three.
const HALF: usize = LEAF / 2 + 1;

/// Edits covering more leaves than this keep the old leaf list instead of their pieces.
const WIDE: usize = if cfg!(test) { 3 } else { 16 };

#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    /// Position in the leaf, or in the document once returned by `Snapshot::pieces`.
    start: u64,
    /// Offset into the backing source.
    off: u64,
    len: u64,
    /// 0 for the original file, otherwise an add block, counted from 1.
    src: u32,
}

impl Piece {
    fn end(&self) -> u64 {
        self.start + self.len
    }
    fn clip(&self, from: u64, to: u64) -> Piece {
        let s = self.start.max(from);
        let e = self.end().min(to);
        Piece { start: s, off: self.off + (s - self.start), len: e.saturating_sub(s), src: self.src }
    }
}

/// Append, merging with the previous piece when the two are contiguous.
fn push(out: &mut Vec<Piece>, p: Piece) {
    if p.len == 0 {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.src == p.src
        && last.off + last.len == p.off
    {
        last.len += p.len;
        return;
    }
    out.push(p);
}

/// Set `start` of the pieces from `from` on; the ones before are already right.
fn renumber(pieces: &mut [Piece], from: usize) {
    let mut pos = from.checked_sub(1).map_or(0, |k| pieces[k].end());
    for p in &mut pieces[from..] {
        p.start = pos;
        pos += p.len;
    }
}

/// A run of neighbouring pieces. There is always at least one leaf, the first starts at
/// 0, and only an empty document has an empty leaf.
#[derive(Clone)]
struct Leaf {
    start: u64,
    pieces: Arc<Vec<Piece>>,
}

/// Spread pieces over half-full leaves, the first one starting at `start`. Joins
/// contiguous pieces and always yields a leaf.
struct Builder {
    leaves: Vec<Leaf>,
    start: u64,
    pieces: Vec<Piece>,
}

impl Builder {
    fn new(start: u64) -> Self {
        Self { leaves: vec![], start, pieces: Vec::with_capacity(HALF + 1) }
    }
    fn push(&mut self, p: Piece) {
        let start = self.pieces.last().map_or(0, Piece::end);
        push(&mut self.pieces, Piece { start, ..p });
        if self.pieces.len() > HALF {
            // The last piece may still grow.
            let last = self.pieces.pop().unwrap();
            self.flush();
            self.pieces.push(Piece { start: 0, ..last });
        }
    }
    fn flush(&mut self) {
        let len = self.pieces.last().map_or(0, Piece::end);
        let pieces = std::mem::replace(&mut self.pieces, Vec::with_capacity(HALF + 1));
        self.leaves.push(Leaf { start: self.start, pieces: Arc::new(pieces) });
        self.start += len;
    }
}

/// An immutable view of the document. Cloning is a few refcount bumps.
#[derive(Clone)]
pub struct Snapshot {
    orig: Arc<Source>,
    /// Append-only. No piece spans two blocks.
    add: Arc<Vec<Arc<Vec<u8>>>>,
    leaves: Arc<Vec<Leaf>>,
    len: u64,
}

impl Snapshot {
    pub fn from_vec(data: Vec<u8>) -> Self {
        Self::from_source(Source::Mem(data))
    }

    fn from_source(src: Source) -> Self {
        let len = src.len() as u64;
        let mut pieces = Vec::new();
        push(&mut pieces, Piece { start: 0, off: 0, len, src: 0 });
        let leaves = vec![Leaf { start: 0, pieces: Arc::new(pieces) }];
        Self { orig: Arc::new(src), add: Arc::default(), leaves: Arc::new(leaves), len }
    }

    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn backing(&self, p: &Piece) -> &[u8] {
        let r = p.off as usize..(p.off + p.len) as usize;
        match p.src {
            0 => self.orig.get(r),
            n => &self.add[n as usize - 1][r],
        }
    }

    /// The leaf holding `pos`, and the index in it of the piece holding `pos`.
    fn find(&self, pos: u64) -> (usize, usize) {
        let k = self.leaves.partition_point(|l| l.start <= pos) - 1;
        let leaf = &self.leaves[k];
        let rel = pos - leaf.start;
        (k, leaf.pieces.partition_point(|p| p.end() <= rel))
    }

    pub fn byte(&self, pos: u64) -> Option<u8> {
        let (k, i) = self.find(pos);
        let leaf = &self.leaves[k];
        let p = leaf.pieces.get(i)?;
        // Just the one byte: a live source fetches whatever it is asked for.
        self.backing(&p.clip(pos - leaf.start, pos - leaf.start + 1)).first().copied()
    }

    /// The parts of pieces inside `range`, with document positions.
    fn pieces(&self, range: Range<u64>) -> impl Iterator<Item = Piece> {
        let end = range.end.min(self.len);
        let (k, mut skip) = self.find(range.start);
        self.leaves[k..]
            .iter()
            .flat_map(move |l| {
                let from = std::mem::take(&mut skip);
                l.pieces[from..].iter().map(|p| Piece { start: l.start + p.start, ..*p })
            })
            .take_while(move |p| p.start < end)
            .map(move |p| p.clip(range.start, end))
            .filter(|p| p.len > 0)
    }

    /// Contiguous slices covering `range`, in order.
    pub fn chunks(&self, range: Range<u64>) -> impl Iterator<Item = &[u8]> {
        self.pieces(range).map(|p| self.backing(&p))
    }

    /// Bytes in `range` (clamped). Borrows when the range is contiguous in memory.
    pub fn slice(&self, range: Range<u64>) -> Cow<'_, [u8]> {
        let mut it = self.chunks(range.clone());
        let Some(first) = it.next() else { return Cow::Borrowed(&[]) };
        let Some(second) = it.next() else { return Cow::Borrowed(first) };
        let mut v = Vec::with_capacity((range.end.min(self.len) - range.start) as usize);
        v.extend_from_slice(first);
        v.extend_from_slice(second);
        it.for_each(|c| v.extend_from_slice(c));
        Cow::Owned(v)
    }

    pub fn all(&self) -> Cow<'_, [u8]> {
        self.slice(0..self.len)
    }

    /// For each byte of `range`: does it differ from the originally opened file?
    pub fn patched_mask(&self, range: Range<u64>) -> Vec<bool> {
        let end = range.end.min(self.len);
        let same_len = self.lines_up();
        let mut out = Vec::with_capacity(end.saturating_sub(range.start) as usize);
        for p in self.pieces(range) {
            if self.untouched(&p) {
                out.extend(std::iter::repeat_n(false, p.len as usize));
            } else if same_len {
                let old = self.orig.get(p.start as usize..p.end() as usize);
                out.extend(self.backing(&p).iter().zip(old).map(|(a, b)| a != b));
            } else {
                out.extend(std::iter::repeat_n(true, p.len as usize));
            }
        }
        out
    }

    /// Can bytes be compared with those at the same offset of the original?
    fn lines_up(&self) -> bool {
        self.len == self.orig.len() as u64
    }

    /// Up to where nothing was put in or taken out: all that is left of the original is at its old place.
    pub fn in_place(&self) -> u64 {
        let mut end = 0;
        for p in self.pieces(0..self.len).filter(|p| p.src == 0) {
            if p.off != p.start {
                return end;
            }
            end = p.end();
        }
        self.len.min(self.orig.len() as u64)
    }

    /// Is this original data where it belongs? Once the length differs nothing is, and data
    /// that has merely shifted does not count as patched.
    fn untouched(&self, p: &Piece) -> bool {
        p.src == 0 && (p.off == p.start || !self.lines_up())
    }

    /// Where something was written, also if it is what was there before.
    pub fn written(&self) -> impl Iterator<Item = Range<u64>> {
        self.pieces(0..self.len).filter(|p| !self.untouched(p)).map(|p| p.start..p.end())
    }

    /// Contiguous runs of patched bytes, up to `limit`.
    pub fn patches(&self, limit: usize) -> Vec<Patch> {
        let same_len = self.lines_up();
        let mut out: Vec<Patch> = Vec::new();
        for p in self.pieces(0..self.len).filter(|p| !self.untouched(p)) {
            for (at, &new) in (p.start..).zip(self.backing(&p)) {
                let old = same_len.then(|| self.orig.get(at as usize..at as usize + 1)[0]);
                if old == Some(new) {
                    continue;
                }
                let full = out.len() == limit;
                match out.last_mut() {
                    Some(l) if l.offset + l.new.len() as u64 == at => {
                        l.new.push(new);
                        l.old.extend(old);
                    }
                    _ if full => return out,
                    _ => out.push(Patch { offset: at, old: old.into_iter().collect(), new: vec![new] }),
                }
            }
        }
        out
    }

    fn write_to(&self, w: &mut impl Write) -> io::Result<()> {
        self.chunks(0..self.len).try_for_each(|c| w.write_all(c))
    }
}

/// `old` is empty when the file changed length, since offsets no longer line up.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub offset: u64,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

type State = (Arc<Vec<Leaf>>, u64);

enum Change {
    Splice { at: u64, removed: Vec<Piece>, inserted: Vec<Piece> },
    /// An edit too wide to list its pieces. Keeps the state on the other side of it, which
    /// shares its leaves with the current one, so undoing is a swap. `at` and `tail` are
    /// the bytes before and after the edit.
    Whole { other: State, at: u64, tail: u64 },
}

struct Edit {
    change: Change,
    group: u64,
}

fn total(p: &[Piece]) -> u64 {
    p.iter().map(|p| p.len).sum()
}

pub struct Buffer {
    snap: Snapshot,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    group: u64,
    /// Undo depth matching what is on disk. `None` once that state is unreachable.
    saved: Option<usize>,
    /// Bumped on every content change; lets views cache derived data.
    pub generation: u64,
    pub path: Option<PathBuf>,
    pub mtime: Option<SystemTime>,
    /// The file our original bytes are mapped from, while it still is that file.
    mapped: Option<PathBuf>,
}

impl Buffer {
    pub fn from_vec(data: Vec<u8>) -> Self {
        Self::from_snapshot(Snapshot::from_vec(data))
    }

    fn from_snapshot(snap: Snapshot) -> Self {
        Self { snap, undo: vec![], redo: vec![], group: 0, saved: Some(0), generation: 0, path: None, mtime: None, mapped: None }
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let path = dunce(fs::canonicalize(path)?);
        let mut b = Self::from_snapshot(Snapshot::from_source(load(&path)?));
        b.mtime = modified(&path);
        b.mapped = matches!(*b.snap.orig, Source::Map(_)).then(|| path.clone());
        b.path = Some(path);
        Ok(b)
    }

    /// Bytes that are fetched when looked at. The length is fixed: edits only overwrite.
    pub fn live(source: Lazy) -> Self {
        Self::from_snapshot(Snapshot::from_source(Source::Lazy(source)))
    }
    pub fn is_live(&self) -> bool {
        matches!(*self.snap.orig, Source::Lazy(_))
    }
    /// Start over with fresh bytes, forgetting edits and undo. Snapshots keep the old ones.
    pub fn refresh(&mut self, source: Lazy) {
        *self = Self { generation: self.generation + 1, ..Self::live(source) };
    }
    /// Which bytes of a live buffer have been looked at.
    pub fn seen(&self) -> Vec<Range<u64>> {
        match &*self.snap.orig {
            Source::Lazy(l) => l.seen(),
            _ => vec![],
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.clone()
    }
    pub fn view(&self) -> &Snapshot {
        &self.snap
    }
    pub fn len(&self) -> u64 {
        self.snap.len
    }
    pub fn is_empty(&self) -> bool {
        self.snap.len == 0
    }
    /// Whether there is something to save. Edits to a live buffer take effect at once.
    pub fn dirty(&self) -> bool {
        !self.is_live() && self.saved != Some(self.undo.len())
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Store `data` contiguously in the add blocks.
    fn append(&mut self, data: &[u8]) -> Piece {
        let add = Arc::make_mut(&mut self.snap.add);
        if add.last().is_none_or(|b| b.len() + data.len() > ADD_BLOCK) {
            add.push(Arc::default());
        }
        let src = add.len() as u32;
        let block = Arc::make_mut(add.last_mut().unwrap());
        let off = block.len() as u64;
        block.extend_from_slice(data);
        Piece { start: 0, off, len: data.len() as u64, src }
    }

    /// Replace `del` bytes at `at` with `ins`; returns the pieces that were there.
    fn splice(&mut self, at: u64, del: u64, ins: &[Piece]) -> Vec<Piece> {
        let added = total(ins);
        let leaves = Arc::make_mut(&mut self.snap.leaves);
        // Leaves and pieces that only touch the range take part too, so that typing extends
        // one piece and undo joins what the edit had cut.
        let i = leaves.partition_point(|l| l.start < at).saturating_sub(1);
        let j = leaves.partition_point(|l| l.start <= at + del);
        let others: Vec<Leaf> = leaves.drain(i + 1..j).collect();
        let base = leaves[i].start;
        let pieces = Arc::make_mut(&mut leaves[i].pieces);
        for l in others {
            pieces.extend(l.pieces.iter().map(|p| Piece { start: l.start - base + p.start, ..*p }));
        }

        let (from, to) = (at - base, at + del - base);
        let a = pieces.partition_point(|p| p.end() < from);
        let b = pieces.partition_point(|p| p.start <= to);
        let mut removed = Vec::new();
        let mut mid = Vec::with_capacity(ins.len() + 2);
        for p in &pieces[a..b] {
            push(&mut mid, p.clip(0, from));
            push(&mut removed, p.clip(from, to));
        }
        ins.iter().for_each(|p| push(&mut mid, *p));
        for p in &pieces[a..b] {
            push(&mut mid, p.clip(to, u64::MAX));
        }
        pieces.splice(a..b, mid);
        renumber(pieces, a);

        if del != added {
            leaves[i + 1..].iter_mut().for_each(|l| l.start = l.start - del + added);
        }
        if leaves[i].pieces.len() > LEAF {
            let mut parts = Builder::new(base);
            leaves[i].pieces.iter().for_each(|p| parts.push(*p));
            parts.flush();
            leaves.splice(i..=i, parts.leaves);
        }
        self.snap.len = self.snap.len - del + added;
        self.generation += 1;
        removed
    }

    /// Remove leaves, never the last one; returns how many bytes they held.
    fn drop_leaves(&mut self, range: Range<usize>) -> u64 {
        let leaves = Arc::make_mut(&mut self.snap.leaves);
        let cut = leaves[range.end].start - leaves[range.start].start;
        leaves[range.end..].iter_mut().for_each(|l| l.start -= cut);
        leaves.drain(range);
        self.snap.len -= cut;
        cut
    }

    /// Exchange the whole content; returns what was there.
    fn swap(&mut self, (leaves, len): State) -> State {
        self.generation += 1;
        (std::mem::replace(&mut self.snap.leaves, leaves), std::mem::replace(&mut self.snap.len, len))
    }

    fn record(&mut self, change: Change, join: bool) {
        if self.saved.is_some_and(|s| s > self.undo.len()) {
            self.saved = None;
        }
        self.redo.clear();
        if !join {
            self.group += 1;
        }
        self.undo.push(Edit { change, group: self.group });
    }

    /// Replace `del` bytes at `at` with `data`. With `join`, the edit becomes part
    /// of the previous undo step, unless that step has been undone since.
    pub fn replace(&mut self, at: u64, del: u64, data: &[u8], join: bool) {
        let at = at.min(self.len());
        let del = del.min(self.len() - at);
        if self.is_live() && del != data.len() as u64 {
            return;
        }
        if del == 0 && data.is_empty() {
            return;
        }
        let ins = if data.is_empty() { vec![] } else { vec![self.append(data)] };
        let i = self.snap.leaves.partition_point(|l| l.start < at);
        let j = self.snap.leaves.partition_point(|l| l.start <= at + del);
        let change = if j > i + WIDE {
            let other = (self.snap.leaves.clone(), self.len());
            let tail = self.len() - at - del;
            let cut = self.drop_leaves(i..j - 1);
            self.splice(at, del - cut, &ins);
            Change::Whole { other, at, tail }
        } else {
            let removed = self.splice(at, del, &ins);
            Change::Splice { at, removed, inserted: ins }
        };
        self.record(change, join);
    }

    /// Overwrite in place, extending the document if `data` runs past the end.
    pub fn overwrite(&mut self, at: u64, data: &[u8], join: bool) {
        self.replace(at, data.len() as u64, data, join);
    }
    pub fn insert(&mut self, at: u64, data: &[u8], join: bool) {
        self.replace(at, 0, data, join);
    }
    pub fn delete(&mut self, range: Range<u64>) {
        self.replace(range.start, range.end - range.start, &[], false);
    }

    /// Replace many equally long, sorted, non-overlapping ranges in a single pass.
    pub fn replace_many(&mut self, starts: &[u64], del: u64, data: &[u8]) {
        if starts.is_empty() || (self.is_live() && del != data.len() as u64) {
            return;
        }
        let ins = self.append(data);
        let old = self.snapshot();
        let mut old = old.pieces(0..old.len);
        let mut cur = old.next();
        let mut out = Builder::new(0);
        let mut copy = |out: &mut Builder, from: u64, to: u64| {
            while let Some(p) = cur {
                if p.end() > from {
                    out.push(p.clip(from, to));
                }
                if p.end() >= to {
                    break;
                }
                cur = old.next();
            }
        };
        let mut pos = 0;
        for &s in starts {
            copy(&mut out, pos, s);
            out.push(ins);
            pos = s + del;
        }
        copy(&mut out, pos, self.snap.len);
        out.flush();
        let other = self.swap((Arc::new(out.leaves), out.start));
        self.record(Change::Whole { other, at: 0, tail: 0 }, false);
    }

    /// Apply the reverse of `change`; returns the range it touched and how to revert that.
    fn revert(&mut self, change: Change) -> (Range<u64>, Change) {
        match change {
            Change::Splice { at, removed, inserted } => {
                self.splice(at, total(&inserted), &removed);
                (at..at + total(&removed), Change::Splice { at, removed: inserted, inserted: removed })
            }
            Change::Whole { other, at, tail } => {
                let other = self.swap(other);
                (at..self.len() - tail, Change::Whole { other, at, tail })
            }
        }
    }

    /// Where the last step changed something, and a number that no other step has.
    pub fn last_change(&self) -> Option<(Range<u64>, usize, u64)> {
        let group = self.undo.last()?.group;
        let range = |e: &Edit| match &e.change {
            Change::Splice { at, inserted, .. } => *at..at + total(inserted),
            Change::Whole { at, tail, .. } => *at..self.snap.len().saturating_sub(*tail).max(*at),
        };
        let all = self.undo.iter().rev().take_while(|e| e.group == group).map(range).reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))?;
        Some((all.start..all.end.min(self.snap.len()), self.undo.len(), self.generation))
    }

    /// Undo one step; returns the range now holding the restored bytes.
    pub fn undo(&mut self) -> Option<Range<u64>> {
        let group = self.undo.last()?.group;
        let mut touched = None;
        while let Some(e) = self.undo.pop_if(|e| e.group == group) {
            let (range, change) = self.revert(e.change);
            touched = Some(range);
            self.redo.push(Edit { change, group });
        }
        touched
    }

    pub fn redo(&mut self) -> Option<Range<u64>> {
        let group = self.redo.last()?.group;
        let mut touched = None;
        while let Some(e) = self.redo.pop_if(|e| e.group == group) {
            let (range, change) = self.revert(e.change);
            touched = Some(range);
            self.undo.push(Edit { change, group });
        }
        touched
    }

    /// Did something else modify the file since we last read or wrote it?
    pub fn changed_on_disk(&self) -> bool {
        match (&self.path, self.mtime) {
            (Some(p), Some(t)) => modified(p).is_some_and(|now| now != t),
            _ => false,
        }
    }

    /// Stop reporting the current state on disk as an outside change.
    pub fn accept_disk_state(&mut self) {
        self.mtime = self.path.as_deref().and_then(modified);
    }

    pub fn save(&mut self, target: &Path) -> io::Result<()> {
        // Resolve links so we replace the file they point at, not the link itself.
        let target = fs::canonicalize(target).map(dunce).unwrap_or_else(|_| target.to_path_buf());
        let meta = fs::metadata(&target).ok();
        if meta.as_ref().is_some_and(|m| m.permissions().readonly()) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "file is read-only"));
        }
        let (tmp, file) = create_temp(&target)?;
        let written = (|| {
            let mut w = io::BufWriter::with_capacity(1 << 20, file);
            self.snap.write_to(&mut w)?;
            let f = w.into_inner().map_err(|e| e.into_error())?;
            if let Some(m) = &meta {
                f.set_permissions(m.permissions())?;
            }
            f.sync_all()
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        let own = self.mapped.as_ref() == Some(&target);
        match fs::rename(&tmp, &target) {
            // The mapping keeps the replaced file alive, and with it the undo history.
            Ok(()) if own => self.mapped = None,
            Ok(()) => {}
            Err(_) if own => self.replace_mapped(&tmp, &target)?,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
        self.saved = Some(self.undo.len());
        self.mtime = modified(&target);
        self.path = Some(target);
        Ok(())
    }

    /// Not every version of Windows and file system can replace a mapped file. Then our own
    /// mapping has to go first, and with it the undo history. If the file cannot be replaced
    /// even so, everything is put back as it was.
    fn replace_mapped(&mut self, tmp: &Path, target: &Path) -> io::Result<()> {
        // Loaded before anything is given up, so there is a whole copy to go on with.
        let new = load(tmp).inspect_err(|_| drop(fs::remove_file(tmp)))?;
        let stamp = || fs::metadata(target).and_then(|m| Ok((m.len(), m.modified()?))).ok();
        let before = stamp();
        self.snap.orig = Arc::new(Source::Mem(vec![]));
        // Cancelled background jobs may hold the mapping for a moment longer.
        let mut result = fs::rename(tmp, target);
        for _ in 0..RETRIES {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            result = fs::rename(tmp, target);
        }
        if result.is_err()
            && before.is_some()
            && stamp() == before
            && let Ok(old) = load(target)
        {
            self.snap.orig = Arc::new(old);
            drop(new);
            let _ = fs::remove_file(tmp);
            return result;
        }
        self.undo.clear();
        self.redo.clear();
        self.saved = None;
        self.generation += 1;
        self.snap = Snapshot::from_source(new);
        self.mapped = Some(if result.is_ok() { target } else { tmp }.to_path_buf());
        result.map_err(|e| {
            io::Error::new(e.kind(), format!("{e}. Your edited copy is safe at {}", tmp.display()))
        })
    }
}

/// A new file beside `target`. Never one that exists: it may hold edits we could not save before.
fn create_temp(target: &Path) -> io::Result<(PathBuf, fs::File)> {
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy();
    let mut n = 0;
    loop {
        let suffix = if n == 0 { String::new() } else { n.to_string() };
        let tmp = target.with_file_name(format!(".{name}.hexed-tmp{suffix}"));
        match fs::File::create_new(&tmp) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            r => return r.map(|f| (tmp, f)),
        }
    }
}

fn load(path: &Path) -> io::Result<Source> {
    let f = fs::File::open(path)?;
    let meta = f.metadata()?;
    if meta.is_dir() {
        return Err(io::Error::new(io::ErrorKind::IsADirectory, "that is a folder"));
    }
    if meta.len() <= IN_MEMORY_LIMIT {
        return fs::read(path).map(Source::Mem);
    }
    // SAFETY: mapping is read-only. Another process truncating the file while it is
    // mapped is the documented hazard; Windows forbids it, and we accept it elsewhere.
    unsafe { memmap2::Mmap::map(&f) }.map(Source::Map)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Strip the `\\?\` prefix `canonicalize` adds on Windows, where that is safe.
fn dunce(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if s.as_bytes().get(1) == Some(&b':') && s.len() < 250 => PathBuf::from(s),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(b: &Buffer) -> Vec<u8> {
        b.view().all().into_owned()
    }

    #[test]
    fn basic_edits_and_undo() {
        let mut b = Buffer::from_vec(b"hello world".to_vec());
        b.overwrite(0, b"J", false);
        b.insert(5, b"!!", false);
        b.delete(7..8);
        assert_eq!(text(&b), b"Jello!!world");
        assert!(b.dirty());
        assert_eq!(b.undo(), Some(7..8));
        b.undo();
        b.undo();
        assert_eq!(text(&b), b"hello world");
        assert!(!b.dirty());
        assert!(b.undo().is_none());
        b.redo();
        b.redo();
        b.redo();
        assert_eq!(text(&b), b"Jello!!world");
    }

    #[test]
    fn joined_edits_undo_together() {
        let mut b = Buffer::from_vec(vec![0; 4]);
        b.overwrite(1, &[0xA0], false);
        b.overwrite(1, &[0xAB], true);
        assert_eq!(text(&b), [0, 0xAB, 0, 0]);
        b.undo();
        assert_eq!(text(&b), [0; 4]);
        b.redo();
        assert_eq!(text(&b), [0, 0xAB, 0, 0]);
    }

    #[test]
    fn overwrite_past_end_extends() {
        let mut b = Buffer::from_vec(vec![1, 2]);
        b.overwrite(1, &[8, 9], false);
        assert_eq!(text(&b), [1, 8, 9]);
        let mut e = Buffer::from_vec(vec![]);
        e.overwrite(0, &[7], false);
        assert_eq!(text(&e), [7]);
    }

    #[test]
    fn replace_many_matches_naive() {
        let mut b = Buffer::from_vec(b"abXXcdXXXXef".to_vec());
        b.insert(0, b"__", false);
        b.replace_many(&[4, 8, 10], 2, b"yyy");
        assert_eq!(text(&b), b"__abyyycdyyyyyyef");
        b.undo();
        assert_eq!(text(&b), b"__abXXcdXXXXef");
        b.redo();
        assert_eq!(text(&b), b"__abyyycdyyyyyyef");
    }

    #[test]
    fn patches_compare_against_original() {
        let mut b = Buffer::from_vec(vec![1, 2, 3, 4, 5]);
        b.overwrite(1, &[9, 3, 8], false);
        assert_eq!(b.view().patched_mask(0..5), [false, true, false, true, false]);
        let p = b.view().patches(10);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], Patch { offset: 1, old: vec![2], new: vec![9] });
        b.insert(0, &[7], false);
        assert_eq!(b.view().patched_mask(0..2), [true, false]);
    }

    #[test]
    fn what_is_in_place_ends_where_the_length_changes() {
        let mut b = Buffer::from_vec((0..16).collect());
        b.overwrite(3, &[9], false);
        assert_eq!(b.view().in_place(), 16);
        b.insert(16, &[1, 2], false);
        assert_eq!(b.view().in_place(), 16);
        b.overwrite(7, &[9], false);
        b.insert(8, &[1], false);
        assert_eq!(b.view().in_place(), 7, "nobody knows which of the two new bytes was put in");
        b.delete(1..2);
        assert_eq!(b.view().in_place(), 1);
    }

    /// A delete and an insert of the same size leave the length alone but shift what is between.
    #[test]
    fn shifted_bytes_are_patches_when_the_length_is_unchanged() {
        let orig: Vec<u8> = (0..16).collect();
        let mut b = Buffer::from_vec(orig.clone());
        b.delete(2..3);
        assert_eq!(b.view().patched_mask(0..15), [false; 15], "nothing lines up, so nothing counts");
        b.insert(10, &[0xEE], false);
        let new = text(&b);
        let differs: Vec<bool> = orig.iter().zip(&new).map(|(a, b)| a != b).collect();
        assert_eq!(b.view().patched_mask(0..16), differs);
        let mut rebuilt = orig;
        for p in b.view().patches(100) {
            let at = p.offset as usize..p.offset as usize + p.new.len();
            assert_eq!(&rebuilt[at.clone()], &p.old[..]);
            rebuilt[at].copy_from_slice(&p.new);
        }
        assert_eq!(rebuilt, new);
    }

    #[test]
    fn dirty_is_permanent_when_saved_state_is_lost() {
        let mut b = Buffer::from_vec(vec![0; 3]);
        b.overwrite(0, &[1], false);
        b.saved = Some(1);
        b.undo();
        assert!(b.dirty());
        b.overwrite(0, &[2], false);
        assert!(b.dirty(), "depth is 1 again but the content differs");
    }

    #[test]
    fn random_edits_match_vec_model() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n.max(1)
        };
        let start: Vec<u8> = (0..200u8).collect();
        let mut b = Buffer::from_vec(start.clone());
        let mut model = start;
        let mut history = vec![model.clone()];
        for _ in 0..3000 {
            let at = rnd(model.len() as u64 + 1);
            let del = rnd(6).min(model.len() as u64 - at);
            let data: Vec<u8> = (0..rnd(6)).map(|_| rnd(256) as u8).collect();
            if del == 0 && data.is_empty() {
                continue;
            }
            b.replace(at, del, &data, false);
            model.splice(at as usize..(at + del) as usize, data);
            assert_eq!(b.len(), model.len() as u64);
            history.push(model.clone());
        }
        assert_eq!(text(&b), model);
        for p in 0..model.len() as u64 {
            assert_eq!(b.view().byte(p), Some(model[p as usize]));
        }
        assert_eq!(b.view().slice(10..60), &model[10..60]);
        while history.len() > 1 {
            history.pop();
            b.undo().unwrap();
            assert_eq!(&text(&b), history.last().unwrap());
        }
        while b.redo().is_some() {}
        assert_eq!(text(&b), model);
    }

    /// The invariants the lookups rely on.
    fn check(s: &Snapshot) {
        let mut pos = 0;
        for l in s.leaves.iter() {
            assert_eq!(l.start, pos);
            assert!(l.pieces.len() <= LEAF);
            assert!(!l.pieces.is_empty() || s.len == 0);
            for p in l.pieces.iter() {
                assert_eq!(l.start + p.start, pos);
                assert!(p.len > 0);
                pos += p.len;
            }
        }
        assert!(!s.leaves.is_empty());
        assert_eq!(s.len, pos);
    }

    #[test]
    fn mixed_edits_groups_and_held_snapshots_match_vec_model() {
        for seed in 1..=12u64 {
            let mut state = seed.wrapping_mul(0x9E3779B97F4A7C15);
            let mut rnd = move |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % n.max(1)
            };
            let mut b = Buffer::from_vec((0..=255).cycle().take(600).collect());
            let mut model = text(&b);
            // The content before each undo step, and after each undone one.
            let (mut undo, mut redo): (Vec<Vec<u8>>, Vec<Vec<u8>>) = (vec![], vec![]);
            let mut held: Vec<(Snapshot, Vec<u8>)> = vec![];
            for step in 0..1500 {
                let len = model.len() as u64;
                let at = rnd(len + 1);
                match rnd(16) {
                    0..=8 => {
                        // Mostly small edits, some spanning many leaves.
                        let del = if rnd(12) == 0 { rnd(len) } else { rnd(6) }.min(len - at);
                        let size = if rnd(12) == 0 { rnd(300) } else { rnd(6) };
                        let data: Vec<u8> = (0..size).map(|_| rnd(256) as u8).collect();
                        if del == 0 && data.is_empty() {
                            continue;
                        }
                        let join = rnd(3) == 0;
                        // Once the previous step has been undone there is nothing to join.
                        let joins = join && b.undo.last().is_some_and(|e| e.group == b.group);
                        if !joins {
                            undo.push(model.clone());
                        }
                        redo.clear();
                        b.replace(at, del, &data, join);
                        model.splice(at as usize..(at + del) as usize, data);
                    }
                    9 | 10 => {
                        let del = rnd(4);
                        let data: Vec<u8> = (0..rnd(5)).map(|_| rnd(256) as u8).collect();
                        let mut starts = vec![];
                        let mut pos = rnd(20);
                        while pos + del <= len {
                            starts.push(pos);
                            pos += del + rnd(30) + u64::from(del == 0);
                        }
                        if starts.is_empty() {
                            continue;
                        }
                        undo.push(model.clone());
                        redo.clear();
                        b.replace_many(&starts, del, &data);
                        for &s in starts.iter().rev() {
                            model.splice(s as usize..(s + del) as usize, data.iter().copied());
                        }
                    }
                    11 | 12 => {
                        assert_eq!(b.undo().is_some(), !undo.is_empty());
                        if let Some(m) = undo.pop() {
                            redo.push(std::mem::replace(&mut model, m));
                        }
                    }
                    13 => {
                        assert_eq!(b.redo().is_some(), !redo.is_empty());
                        if let Some(m) = redo.pop() {
                            undo.push(std::mem::replace(&mut model, m));
                        }
                    }
                    _ => {
                        if held.len() == 8 {
                            held.swap_remove(rnd(8) as usize);
                        }
                        held.push((b.snapshot(), model.clone()));
                    }
                }
                check(b.view());
                assert_eq!(b.view().all(), &model[..], "seed {seed}, step {step}");
                let (from, to) = (at.min(b.len()), (at + rnd(80)).min(b.len()));
                assert_eq!(b.view().slice(from..to), &model[from as usize..to as usize]);
                assert_eq!(b.view().byte(at), model.get(at as usize).copied());
                assert_eq!(b.view().patched_mask(from..to).len() as u64, to - from);
                for (snap, was) in &held {
                    assert_eq!(snap.all(), &was[..], "a snapshot changed: seed {seed}, step {step}");
                }
            }
            while b.undo().is_some() {
                model = undo.pop().unwrap();
                check(b.view());
                assert_eq!(b.view().all(), &model[..]);
            }
            assert!(undo.is_empty());
            for (snap, was) in &held {
                assert_eq!(snap.all(), &was[..]);
            }
        }
    }

    #[test]
    fn wide_edits_report_the_range_they_touched() {
        let mut b = Buffer::from_vec(vec![0; 1000]);
        let starts: Vec<u64> = (0..200).map(|i| i * 5).collect();
        b.replace_many(&starts, 1, b"xy");
        assert_eq!(b.len(), 1200);
        b.replace(100, 1000, b"abc", false);
        assert!(matches!(b.undo.last().unwrap().change, Change::Whole { .. }));
        assert_eq!(b.len(), 203);
        assert_eq!(b.undo(), Some(100..1100));
        assert_eq!(b.redo(), Some(100..103));
        b.undo();
        assert_eq!(b.undo(), Some(0..1000));
        assert_eq!(b.redo(), Some(0..1200));
    }

    #[test]
    fn typing_and_undo_leave_no_fragments() {
        let mut b = Buffer::from_vec(vec![0; 100]);
        (0..40).for_each(|i| b.overwrite(20 + i, &[1], false));
        assert_eq!(b.view().chunks(0..100).count(), 3);
        while b.undo().is_some() {}
        assert_eq!(b.view().chunks(0..100).count(), 1);
    }

    #[test]
    fn save_roundtrip_keeps_undo() {
        let dir = std::env::temp_dir().join(format!("hexed-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.bin");
        fs::write(&f, b"original").unwrap();
        let mut b = Buffer::open(&f).unwrap();
        b.overwrite(0, b"O", false);
        b.save(&f).unwrap();
        assert!(!b.dirty() && !b.changed_on_disk());
        assert_eq!(fs::read(&f).unwrap(), b"Original");
        b.undo();
        assert!(b.dirty());
        assert_eq!(text(&b), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "temp file cleaned up");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mapped_file_can_replace_itself() {
        let dir = std::env::temp_dir().join(format!("hexed-map-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("big.bin");
        fs::write(&f, vec![7u8; 100_000]).unwrap();
        let file = fs::File::open(&f).unwrap();
        let map = unsafe { memmap2::Mmap::map(&file) }.unwrap();
        drop(file);
        let mut b = Buffer::from_snapshot(Snapshot::from_source(Source::Map(map)));
        b.path = Some(dunce(fs::canonicalize(&f).unwrap()));
        b.insert(50, b"inserted", false);
        b.save(&f).unwrap();
        assert!(!b.dirty());
        assert_eq!(fs::read(&f).unwrap().len(), 100_008);
        assert_eq!(b.view().slice(50..58), &b"inserted"[..]);
        drop(b);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A file big enough to be mapped, opened and edited.
    fn mapped(name: &str) -> (PathBuf, PathBuf, Buffer) {
        let dir = std::env::temp_dir().join(format!("hexed-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("big.bin");
        fs::write(&f, vec![7u8; 100_000]).unwrap();
        let mut b = Buffer::open(&f).unwrap();
        assert!(matches!(*b.snap.orig, Source::Map(_)));
        b.insert(50, b"EDITED", false);
        (dir, f, b)
    }

    fn files(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn saving_a_mapped_file_keeps_undo() {
        let (dir, f, mut b) = mapped("undo");
        b.save(&f).unwrap();
        assert!(!b.dirty());
        b.undo();
        assert_eq!(text(&b), [7; 100_000]);
        b.save(&f).unwrap();
        assert_eq!(fs::read(&f).unwrap(), [7; 100_000]);
        b.redo();
        assert_eq!(b.view().slice(50..56), &b"EDITED"[..]);
        assert_eq!(files(&dir), 1);
        drop(b);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn giving_up_the_mapping_replaces_the_file() {
        let (dir, f, mut b) = mapped("give-up");
        let (target, want) = (b.path.clone().unwrap(), text(&b));
        let (tmp, _) = create_temp(&target).unwrap();
        fs::write(&tmp, &want).unwrap();
        b.replace_mapped(&tmp, &target).unwrap();
        assert!(text(&b) == want && fs::read(&f).unwrap() == want && !b.can_undo());
        assert_eq!((files(&dir), b.mapped.clone()), (1, Some(target)));
        drop(b);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_save_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, f, mut b) = mapped("locked");
        let want = text(&b);
        // Others may read the file but not replace it.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
        for _ in 0..2 {
            assert!(b.save(&f).is_err());
            assert!(text(&b) == want && b.dirty() && b.can_undo());
            assert_eq!(files(&dir), 1);
        }
        drop(held);
        b.undo();
        assert_eq!(text(&b), [7; 100_000]);
        b.redo();
        b.save(&f).unwrap();
        assert!(fs::read(&f).unwrap() == want && !b.dirty());
        drop(b);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rescued_edits_survive_further_saves() {
        let (dir, f, mut b) = mapped("rescue");
        let want = text(&b);
        // The original is gone and its place cannot be taken, so there is nothing to go back to.
        fs::remove_file(&f).unwrap();
        fs::create_dir(&f).unwrap();
        let target = b.path.clone().unwrap();
        let (copy, _) = create_temp(&target).unwrap();
        fs::write(&copy, &want).unwrap();
        let said = b.replace_mapped(&copy, &target).unwrap_err().to_string();
        assert!(said.ends_with(&format!("safe at {}", copy.display())), "{said}");
        for _ in 0..2 {
            assert!(b.save(&f).is_err());
            assert!(text(&b) == want && fs::read(&copy).unwrap() == want);
            assert_eq!(files(&dir), 2);
        }
        fs::remove_dir(&f).unwrap();
        b.save(&f).unwrap();
        assert!(fs::read(&f).unwrap() == want && !b.dirty());
        drop(b);
        fs::remove_dir_all(&dir).unwrap();
    }
}
