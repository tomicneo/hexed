//! The blocks that the decompiler works with, as boxes with statements in them and with ways between them.
//!
//! It prints them one after the other with labels and jumps, as `goto` would need them. Here the ways out
//! say all that, so both go, and so do blocks in which nothing is left.
use super::{
    print::{Printed, Reader, Token, What},
    *,
};
use ghidra_decompiler::{block::BlockId, error::Result as Made, funcdata::Funcdata, op::{OpId, PcodeOp}, opcodes::OpCode, space::SpaceType};
use std::collections::HashMap;

/// Of a `for` the text has the first and the last part in its head, and so not among the statements.
/// Returns what `hide` takes back.
pub fn show_loops(f: &mut Funcdata) -> Vec<OpId> {
    let (mut todo, mut out) = (vec![f.get_structure()], vec![]);
    while let Some(b) = todo.pop() {
        let b = f.block(b);
        todo.extend(b.get_list());
        out.extend(b.get_iterate_op().into_iter().chain(b.get_initialize_op()));
    }
    out.iter().for_each(|&op| f.op_mut(op).clear_flag(PcodeOp::NONPRINTING));
    out
}

pub fn hide(f: &mut Funcdata, all: Vec<OpId>) {
    all.into_iter().for_each(|op| f.op_mark_non_printing(op));
}

/// The value of a case, or `None` for all the others.
type Case = Option<(u64, String)>;

/// A block as the decompiler has it.
struct Raw {
    /// Its first instruction, for one in which nothing is said.
    at: Option<u64>,
    tokens: Range<usize>,
    /// Where each way leads, and for which cases of a switch.
    out: Vec<(usize, Way, Vec<Case>)>,
    jump: Option<u64>,
}

/// Make boxes of `flat`, which is printed block by block. The names of cases are those in `text`.
pub fn boxes(r: &mut Reader, text: &Printed, flat: &Printed, columns: u32) -> Made<Boxes> {
    let f = &*r.f;
    let graph = f.get_basic_blocks();
    let mut order: Vec<BlockId> = f.block(graph).get_list().to_vec();
    if let Some(n) = order.iter().position(|b| f.block(*b).is_entry_point()) {
        order[..=n].rotate_right(1);
    }
    let nth: HashMap<BlockId, usize> = order.iter().enumerate().map(|(n, b)| (*b, n)).collect();
    let printed: HashMap<BlockId, Range<usize>> = flat.blocks.iter().cloned().collect();
    let names = cases(text);
    let raw: Vec<Raw> = order.iter().map(|&b| {
        let tokens = printed.get(&b).cloned().unwrap_or_default();
        let (out, jump) = ways(f, b, &nth, &names);
        let at = f.block_first_op(b).map(|op| f.op(op).get_addr().get_offset());
        Raw { at, tokens: told(flat, tokens), out, jump }
    }).collect();

    // Where one comes out who goes to a block, behind those that say nothing.
    let silent = |b: usize| b != 0 && raw[b].tokens.is_empty() && raw[b].out.len() == 1;
    let behind = |b: usize| {
        let mut to = b;
        for _ in 0..raw.len() {
            if !silent(to) {
                return to;
            }
            to = raw[to].out[0].0;
        }
        // A loop of nothing but such blocks. One of them has to stay, whichever way one comes to it.
        let mut least = to;
        for _ in 0..raw.len() {
            to = raw[to].out[0].0;
            least = least.min(to);
        }
        least
    };
    let ends: Vec<usize> = (0..raw.len()).map(behind).collect();
    let kept: Vec<usize> = (0..raw.len()).filter(|&b| ends[b] == b).collect();
    let mut heads: Vec<Vec<Case>> = vec![vec![]; raw.len()];
    let mut blocks = vec![];
    for &b in &kept {
        let mut out: Vec<(usize, Way)> = vec![];
        for (to, way, cases) in &raw[b].out {
            let to = ends[*to];
            for c in cases {
                if !heads[to].contains(c) {
                    heads[to].push(c.clone());
                }
            }
            match out.iter_mut().find(|o| kept[o.0] == to) {
                // Both ways are the same one.
                Some(o) => o.1 = if o.1 == Way::Case { Way::Case } else { Way::Always },
                None => out.push((kept.partition_point(|k| *k < to), *way)),
            }
        }
        let jump = raw[b].jump.filter(|_| out.len() == 2);
        blocks.push(Block { lines: 0..0, out, jump });
    }

    let mut out = Writer { text: String::new(), marks: vec![], columns };
    // Without the names of the variables, which stand below the bracket.
    let first = flat.blocks.iter().map(|b| b.1.start).min().unwrap_or(flat.tokens.len());
    let name = flat.tokens[..first].iter().position(|t| matches!(&t.what, What::Known(Means::Function(_)))).unwrap_or(0);
    let head = flat.tokens[name..first].iter().position(|t| flat.word(t) == "{").map_or(first, |n| name + n);
    out.put(r, flat, 0..head)?;
    for (block, &b) in blocks.iter_mut().zip(&kept) {
        if !out.text.is_empty() {
            out.text += "\n";
        }
        let from = if b == 0 { 1 } else { out.line() };
        out.cases(std::mem::take(&mut heads[b]));
        out.put(r, flat, raw[b].tokens.clone())?;
        if raw[b].tokens.is_empty() && b != 0 {
            let start = out.text.len() as u32;
            out.text += if block.out.is_empty() { "/* It ends here */\n" } else { "/* It goes round here for ever */\n" };
            out.marks.push(Mark { range: start..out.text.len() as u32 - 1, kind: Kind::Comment, at: raw[b].at, means: Means::Nothing });
        }
        // The head of the function stands alone if its first block says nothing.
        if out.text.ends_with("\n\n") {
            out.text.pop();
        }
        block.lines = from..out.line();
    }
    Ok(Boxes { text: out.text, marks: out.marks, blocks })
}

/// How each case is written in the text, by the first operation of what it leads to and its value.
fn cases(text: &Printed) -> HashMap<(Option<OpId>, u64), String> {
    let mut out = HashMap::new();
    for (n, _) in text.tokens.iter().enumerate().filter(|(_, t)| t.kind == Kind::Keyword && text.word(t) == "case") {
        let name = || text.tokens[n + 1..].iter().take_while(|t| text.word(t) != ":");
        let first = name().find_map(|t| match t.what { What::Known(Means::Constant(v)) => Some((t.op.map(|o| o.id), v)), _ => None });
        if let Some(key) = first {
            out.insert(key, name().map(|t| text.word(t)).collect());
        }
    }
    out
}

/// The ways out of a block, and the instruction that jumps on the first of two.
fn ways(f: &Funcdata, b: BlockId, nth: &HashMap<BlockId, usize>, names: &HashMap<(Option<OpId>, u64), String>) -> (Vec<(usize, Way, Vec<Case>)>, Option<u64>) {
    let block = f.block(b);
    let last = f.block_last_op(b);
    let to = |i: i32| nth.get(&block.get_out(i)).copied();
    let code = last.map(|op| f.op(op).code());
    match (block.size_out(), last, code) {
        (2, Some(op), Some(OpCode::Cbranch)) => {
            let o = f.op(op);
            // Usually the second one is where the condition holds. Where the decompiler has turned the two
            // round, it writes the condition as it was before.
            let holds = if o.is_fallthru_true() { 0 } else { 1 };
            // Some instructions go on in themselves, and there is no jump to see in the disassembly.
            let jumps = f.vn(o.get_in(0)).get_space().is_some_and(|s| s.get_type() == SpaceType::Processor);
            let out = [(holds, Way::Taken), (1 - holds, Way::Falls)].into_iter().filter_map(|(i, way)| Some((to(i)?, way, vec![]))).collect();
            (out, jumps.then(|| o.get_addr().get_offset()))
        }
        (n, Some(op), Some(OpCode::Branchind)) => {
            let table = f.find_jump_table(op).map(|t| f.jump_table(t));
            let out = (0..n).filter_map(|i| {
                let target = block.get_out(i);
                let mut cases = vec![];
                if let Some(t) = table {
                    let first = f.block_first_op(target);
                    let value = |k: i32| Some(t.get_label_by_index(t.get_index_by_block(f, target, k).ok()?));
                    // The one that all others go to has values too: those that the table leads there.
                    cases.extend((0..).map_while(value).filter(|_| !block.is_default_branch(i)).map(|v| Some((v, names.get(&(first, v)).cloned().unwrap_or_else(|| number(v))))));
                }
                if block.is_default_branch(i) {
                    cases.push(None);
                }
                Some((to(i)?, Way::Case, cases))
            }).collect();
            (out, None)
        }
        (n, ..) => ((0..n).filter_map(|i| Some((to(i)?, Way::Always, vec![]))).collect(), None),
    }
}

fn number(v: u64) -> String {
    match v as i64 {
        n @ -9..=9 => n.to_string(),
        _ => format!("0x{v:x}"),
    }
}

/// What is left of the tokens of a block without its label and its jumps.
fn told(flat: &Printed, mut all: Range<usize>) -> Range<usize> {
    let is = |n: usize, kind: Kind, word: &str| flat.tokens[n].kind == kind && flat.word(&flat.tokens[n]) == word;
    // A label that has no name is a colon alone.
    if !all.is_empty() && (flat.tokens[all.start].kind == Kind::Label || is(all.start, Kind::Sign, ":")) {
        all.start = all.clone().find(|&n| is(n, Kind::Sign, ":")).map_or(all.end, |n| n + 1);
    }
    // Behind `if (x)` stands where it goes, and `switch (x)` ends as a statement does.
    if let Some(n) = all.clone().rfind(|&n| is(n, Kind::Keyword, "goto")) {
        all.end = n;
    } else if let Some(n) = all.clone().rfind(|&n| is(n, Kind::Keyword, "switch")) && all.len() > 1 && n < all.end - 1 && is(all.end - 1, Kind::Sign, ";") {
        all.end -= 1;
    }
    all
}

struct Writer {
    text: String,
    marks: Vec<Mark>,
    columns: u32,
}

impl Writer {
    /// The line that is written next, counted from 1.
    fn line(&self) -> u32 {
        self.text.matches('\n').count() as u32 + 1
    }

    /// Whole lines, with as much less room before them as all statements have.
    fn put(&mut self, r: &mut Reader, from: &Printed, tokens: Range<usize>) -> Made<()> {
        const INDENT: usize = 4;
        let all: &[Token] = &from.tokens[tokens];
        let Some(first) = all.first() else { return Ok(()) };
        let before = from.text[..first.range.start as usize].rfind('\n').map_or(0, |i| i + 1);
        let indent = (first.range.start as usize - before).min(INDENT);
        let mut done = first.range.start as usize;
        for t in all {
            let gap = &from.text[done..t.range.start as usize];
            match gap.rfind('\n') {
                Some(n) => {
                    self.text += "\n";
                    // Remarks stand far to the right in the text, for which no box is wide enough.
                    self.text += match t.kind {
                        Kind::Comment if from.word(t).starts_with("/*") => "",
                        Kind::Comment => "   ",
                        _ => gap[n + 1..].get(indent..).unwrap_or(""),
                    };
                }
                None => self.text += gap,
            }
            let start = self.text.len() as u32;
            self.text += from.word(t);
            let (kind, at, means) = r.mark(from, t)?;
            self.marks.push(Mark { range: start..self.text.len() as u32, kind, at, means });
            done = t.range.end as usize;
        }
        self.text += "\n";
        Ok(())
    }

    /// `case 1: case 2:`, over as many lines as it takes.
    fn cases(&mut self, all: Vec<Case>) {
        let mut wide = 0;
        for case in &all {
            let parts = match case {
                Some((v, name)) => vec![("case", Kind::Keyword, Means::Nothing), (&**name, Kind::Constant, Means::Constant(*v)), (":", Kind::Sign, Means::Nothing)],
                None => vec![("default", Kind::Keyword, Means::Nothing), (":", Kind::Sign, Means::Nothing)],
            };
            let own = parts.iter().map(|p| p.0.len()).sum::<usize>() + 2;
            if wide > 0 {
                self.text += if wide + own > self.columns as usize { "\n" } else { " " };
                wide = if self.text.ends_with('\n') { 0 } else { wide };
            }
            wide += own;
            for (n, (word, kind, means)) in parts.iter().enumerate() {
                self.text += if n == 1 && *kind == Kind::Constant { " " } else { "" };
                let start = self.text.len() as u32;
                self.text += word;
                self.marks.push(Mark { range: start..self.text.len() as u32, kind: *kind, at: None, means: means.clone() });
            }
        }
        if !all.is_empty() {
            self.text += "\n";
        }
    }
}
