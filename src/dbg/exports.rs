//! What a loaded module offers by name, read from its own memory once.
use super::Module;
use std::{ops::Range, rc::Rc, sync::Arc};

/// A program can write its own table, and must not keep us busy with it. Real ones are smaller, have
/// no more names than their 16-bit numbers can tell apart, and none that is longer.
const LIMIT: u32 = 32 << 20;
const NAMES: u32 = 1 << 16;
const NAME: usize = 4096;

#[derive(Default)]
pub struct Exports {
    /// The table itself and its offset. What an export has in there is not code but the name of the
    /// export in another module that takes its place.
    table: Vec<u8>,
    start: u32,
    /// Where each name is in the table, and the offset of what it names. Sorted by name.
    names: Vec<(Range<usize>, u32)>,
    /// Offsets with the place in `names`, sorted.
    places: Vec<(u32, u32)>,
}

impl Exports {
    /// `read` fills a buffer from an offset in the module on, and says how much of it.
    pub fn read(read: &dyn Fn(u64, &mut [u8]) -> usize) -> Self {
        Self::parse(read).unwrap_or_default()
    }

    fn parse(read: &dyn Fn(u64, &mut [u8]) -> usize) -> Option<Self> {
        let u32 = |rva: u64| {
            let mut b = [0; 4];
            (read(rva, &mut b) == 4).then(|| u32::from_le_bytes(b))
        };
        let optional = u32(0x3C)? as u64 + 24;
        let directory = optional + if u32(optional)? as u16 == 0x20B { 112 } else { 96 };
        let (start, size) = (u32(directory)?, u32(directory + 4)?);
        let mut table = vec![0; Some(size).filter(|s| (40..LIMIT).contains(s))? as usize];
        // What cannot be read stays zero, and gives no names.
        read(start as u64, &mut table);
        // The one at `index` in a list of values of `len` bytes.
        let value = |list: u32, index: u32, len: usize| table.get(list.checked_sub(start)? as usize + index as usize * len..)?.get(..len);
        let word = |list: u32, index: u32| value(list, index, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let [count, functions, list, ordinals] = [6, 7, 8, 9].map(|i| word(start, i));
        let (functions, list, ordinals) = (functions?, list?, ordinals?);
        let mut names: Vec<(Range<usize>, u32)> = (0..count?.min(NAMES))
            .filter_map(|i| {
                let at = word(list, i)?.checked_sub(start)? as usize;
                let len = table.get(at..)?.iter().take(NAME).position(|b| *b == 0)?;
                let function = value(ordinals, i, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))?;
                Some((at..at + len, word(functions, function.into())?))
            })
            .collect();
        names.sort_by(|a, b| table[a.0.clone()].cmp(&table[b.0.clone()]));
        let mut places: Vec<_> = names.iter().zip(0..).map(|(n, i)| (n.1, i)).collect();
        places.sort_unstable();
        Some(Self { table, start, names, places })
    }

    /// Offset of an export from the module's base.
    pub fn find(&self, name: &str) -> Option<u32> {
        self.names.binary_search_by(|n| self.table[n.0.clone()].cmp(name.as_bytes())).ok().map(|i| self.names[i].1)
    }

    /// Whether another module has what is asked for: its name is written at this offset.
    pub fn elsewhere(&self, rva: u32) -> bool {
        rva.checked_sub(self.start).is_some_and(|at| (at as usize) < self.table.len())
    }

    /// What is written there then: a library without its ending, a dot and the name.
    fn leads(&self, rva: u32) -> Option<String> {
        let text = self.table.get(rva.checked_sub(self.start)? as usize..)?;
        let text = &text[..text.len().min(512)];
        Some(String::from_utf8_lossy(&text[..text.iter().position(|b| *b == 0).unwrap_or(text.len())]).into_owned())
    }

    /// A name as it is really written, for somebody who types it in small letters.
    pub fn spelled(&self, name: &str) -> Option<String> {
        if self.find(name).is_some() {
            return Some(name.into());
        }
        let same = |n: &&(Range<usize>, u32)| self.table[n.0.clone()].eq_ignore_ascii_case(name.as_bytes());
        self.names.iter().find(same).map(|n| String::from_utf8_lossy(&self.table[n.0.clone()]).into_owned())
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The first of the names that a place has.
    pub fn name(&self, rva: u32) -> Option<Arc<str>> {
        let i = self.places.partition_point(|p| p.0 < rva);
        let p = self.places.get(i).filter(|p| p.0 == rva && !self.elsewhere(rva))?;
        Some(String::from_utf8_lossy(&self.table[self.names[p.1 as usize].0.clone()]).into())
    }
}

/// Where the export `name` of a module is, in whichever of the modules it really is. `of` has the table of the
/// one at an address. `Ok(None)` while the module has not loaded, an error is a sentence for the user.
pub fn find(modules: &[Module], of: &mut dyn FnMut(u64) -> Rc<Exports>, module: &str, name: &str) -> Result<Option<u64>, String> {
    let Some(m) = modules.iter().find(|m| m.name.eq_ignore_ascii_case(module)) else { return Ok(None) };
    let (mut base, mut led) = (m.base, None);
    let mut name = name.to_string();
    // One can lead to the next, and in a broken module around in a circle.
    for _ in 0..8 {
        let exports = of(base);
        let Some(rva) = exports.find(&name) else { break };
        if !exports.elsewhere(rva) {
            return Ok(Some(base + rva as u64));
        }
        let to = exports.leads(rva).unwrap_or_default();
        let Some((library, export)) = to.rsplit_once('.') else { break };
        let next = library_of(modules, of, library, export);
        name = export.into();
        led = Some(to.clone());
        let Some(next) = next else { break };
        base = next;
    }
    Err(led.map_or_else(|| format!("{module} has no export of this name"), |to| format!("It leads to {to}, which is not there")))
}

/// The module that a forwarded export means, by its base.
fn library_of(modules: &[Module], of: &mut dyn FnMut(u64) -> Rc<Exports>, library: &str, export: &str) -> Option<u64> {
    let file = format!("{library}.dll");
    if let Some(m) = modules.iter().find(|m| m.name.eq_ignore_ascii_case(&file)) {
        return Some(m.base);
    }
    // Names like `api-ms-win-core-heap-l1-1-0` stand for a module that only the loader knows. It is
    // the one that really has the export, most often one of these two.
    let set = library.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("api-") || s.eq_ignore_ascii_case("ext-"));
    let mut all: Vec<_> = modules.iter().filter(|m| set && !m.name.ends_with("(64-bit)")).map(|m| (m.name.to_ascii_lowercase(), m.base)).collect();
    all.sort_by_key(|m| !matches!(m.0.as_str(), "kernelbase.dll" | "ucrtbase.dll"));
    all.into_iter().map(|m| m.1).find(|base| {
        let exports = of(*base);
        exports.find(export).is_some_and(|rva| !exports.elsewhere(rva))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module that is nothing but a table of `size` bytes at `start`, with one long text of `a` behind the lists.
    /// Name `i` begins at `names(i)` in it, and stands for the function at offset `i + 1`.
    fn table(start: u32, size: u32, count: u32, names: impl Fn(u32) -> u32) -> Exports {
        let mut b = vec![b'a'; size as usize];
        *b.last_mut().unwrap() = 0;
        let (list, ordinals, functions) = (40, 40 + count * 4, 40 + count * 6);
        let mut put = |at: u32, v: &[u8]| {
            if let Some(b) = b.get_mut(at as usize..at as usize + v.len()) {
                b.copy_from_slice(v);
            }
        };
        for (at, v) in [(24, count), (28, start.wrapping_add(functions)), (32, start.wrapping_add(list)), (36, start.wrapping_add(ordinals))] {
            put(at, &v.to_le_bytes());
        }
        for i in 0..count {
            put(list + i * 4, &start.wrapping_add(names(i)).to_le_bytes());
            put(ordinals + i * 2, &(i as u16).to_le_bytes());
            put(functions + i * 4, &(i + 1).to_le_bytes());
        }
        Exports::read(&|rva, out| {
            let header: &[(u64, u32)] = &[(0x3C, 0x40), (0x58, 0x20B), (0x58 + 112, start), (0x58 + 116, size)];
            if let Some((_, v)) = header.iter().find(|h| h.0 == rva) {
                out.copy_from_slice(&v.to_le_bytes());
                return 4;
            }
            let Some(from) = rva.checked_sub(start as u64).and_then(|at| b.get(at as usize..)) else { return 0 };
            let n = from.len().min(out.len());
            out[..n].copy_from_slice(&from[..n]);
            n
        })
    }

    /// Copied out one by one they would take far more room than the table.
    #[test]
    fn names_that_share_one_text() {
        let size = 1 << 16;
        let all = table(0x1000, size, 1 << 12, |i| size - 1 - i);
        assert_eq!(all.names.len(), NAME.min(1 << 12));
        // The longest that is still a name.
        assert_eq!(all.find(&"a".repeat(NAME - 1)), Some(NAME as u32));
        assert_eq!((all.name(3).as_deref(), all.find("b"), all.name(NAME as u32 + 1)), (Some("aa"), None, None));
        assert!(table(0x1000, size, 1 << 12, |i| 0xB000 + i).names.is_empty(), "too long for names");
        assert!(all.elsewhere(0x1000) && all.elsewhere(0x1000 + size - 1) && !all.elsewhere(0xFFF) && !all.elsewhere(0x1000 + size));
    }

    #[test]
    fn tables_at_the_end_of_all_offsets() {
        for (start, size) in [(0xFFFF_FFF0, 0x1000), (u32::MAX, 0x1000), (0xFFFF_F000, 0x1000), (0, 0x1000), (0xFFFF_FFFF, 0xFFFF_FFFF >> 8), (0, 39)] {
            let all = table(start, size, 4, |i| 0x800 + i);
            assert!(all.find("a").is_none() && all.name(start).is_none(), "{start:X}");
        }
    }
}
