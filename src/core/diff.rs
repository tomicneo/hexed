//! Position-for-position comparison of two files.
use super::{buffer::Snapshot, jobs::Token};
use rayon::prelude::*;
use std::ops::Range;

const CHUNK: u64 = 1 << 20;
/// Differences closer than this read as one change.
const GAP: u64 = 8;

/// Ranges that differ, in order. A longer file differs over its whole tail.
pub fn diff(a: &Snapshot, b: &Snapshot, token: &Token) -> Vec<Range<u64>> {
    let common = a.len().min(b.len());
    token.set_total(common);
    let starts: Vec<u64> = (0..common).step_by(CHUNK as usize).collect();
    let parts: Vec<Vec<Range<u64>>> = starts
        .par_iter()
        .map(|&s| {
            let mut out = vec![];
            if token.cancelled() {
                return out;
            }
            let r = s..(s + CHUNK).min(common);
            let (x, y) = (a.slice(r.clone()), b.slice(r));
            if x != y {
                for i in 0..x.len() {
                    if x[i] != y[i] {
                        join(&mut out, s + i as u64..s + i as u64 + 1);
                    }
                }
            }
            token.advance(CHUNK);
            out
        })
        .collect();
    let mut out = vec![];
    parts.into_iter().flatten().for_each(|r| join(&mut out, r));
    let longest = a.len().max(b.len());
    if longest > common {
        join(&mut out, common..longest);
    }
    out
}

fn join(out: &mut Vec<Range<u64>>, r: Range<u64>) {
    match out.last_mut() {
        Some(l) if r.start - l.end <= GAP => l.end = r.end,
        _ => out.push(r),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_neighbours_and_reports_the_tail() {
        let mut a = vec![0u8; CHUNK as usize + 100];
        let mut b = a.clone();
        b.push(1);
        for i in [10, 12, 40, CHUNK as usize - 1, CHUNK as usize] {
            a[i] = 7;
        }
        let d = diff(&Snapshot::from_vec(a), &Snapshot::from_vec(b), &Token::default());
        assert_eq!(d, [10..13, 40..41, CHUNK - 1..CHUNK + 1, CHUNK + 100..CHUNK + 101]);
    }

    #[test]
    fn identical_files_do_not_differ() {
        let s = Snapshot::from_vec(vec![5; 1000]);
        assert!(diff(&s, &s.clone(), &Token::default()).is_empty());
    }
}
