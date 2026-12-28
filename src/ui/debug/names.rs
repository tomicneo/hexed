//! What an address or value stands for: a name, a string, or what it points to.
use crate::{
    core::{
        ask::{Ask, Func, Scope, Value},
        buffer::Snapshot,
    },
    dbg::{
        Memory, Region, Session, View,
        moment::{Moment, When, text},
    },
    re::{evidence::Evidence, image::Image},
    ui::{doc::Doc, source},
};
use std::collections::HashMap;

/// Everything there is to look at while drawing one frame.
#[derive(Clone, Copy)]
pub struct Eyes<'a> {
    pub view: &'a View,
    pub image: Option<&'a Image>,
    /// The memory document, for the lines of the source.
    pub doc: Option<&'a Doc>,
    /// What is looked at, with the call that was chosen.
    pub moment: Option<&'a Moment>,
    /// What is known about the program's memory.
    pub ev: Option<&'a Evidence<'a>>,
    /// Reads the program directly. Without it the bytes of the memory document have to do.
    pub memory: Option<&'a dyn Memory>,
    pub bytes: Option<&'a Snapshot>,
    pub session: Option<&'a Session>,
    /// What to do before anything can be changed.
    pub locked: &'static str,
    /// What to say of bytes that are not there.
    pub missing: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Name,
    Text,
    Number,
    /// What the pointed-to memory holds.
    Pointee,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hint {
    pub text: String,
    pub kind: Kind,
}

/// Hints for values already looked at during this stop.
#[derive(Default)]
pub struct Cache {
    key: Option<(u32, When, u64, u64, u64)>,
    hints: HashMap<u64, Option<Hint>>,
}

impl Cache {
    /// Forget everything unless `key` still holds.
    pub fn keep(&mut self, key: (u32, When, u64, u64, u64)) {
        if self.key != Some(key) {
            (self.key, self.hints) = (Some(key), HashMap::new());
        }
    }
    pub fn hint(&mut self, eyes: &Eyes, value: u64) -> Option<Hint> {
        self.hints.entry(value).or_insert_with(|| eyes.describe(value)).clone()
    }
}

pub fn region_at(view: &View, va: u64) -> Option<&Region> {
    let i = view.regions.partition_point(|r| r.range.start <= va).checked_sub(1)?;
    view.regions.get(i).filter(|r| r.range.contains(&va))
}

/// Characters of a text that are read at first.
const LONG: usize = 60;

impl Eyes<'_> {
    /// Whether the program is looked at as it stands.
    pub fn now(&self) -> bool {
        self.moment.is_none_or(|m| m.when == When::Now)
    }

    /// Fill `out` from `va` on; returns how many bytes were there.
    pub fn read(&self, va: u64, out: &mut [u8]) -> usize {
        if let Some(n) = self.memory.map(|m| m.read(va, out)).filter(|n| *n > 0) {
            return n;
        }
        let Some((bytes, at)) = self.bytes.zip(self.image.and_then(|i| i.va_to_offset(va))) else { return 0 };
        let b = bytes.slice(at..at.saturating_add(out.len() as u64));
        out[..b.len()].copy_from_slice(&b);
        b.len()
    }

    /// The pointer-sized value stored at `va`.
    pub fn pointer(&self, va: u64) -> Option<u64> {
        let n = self.view.arch.ptr_size();
        let mut b = [0; 8];
        (self.read(va, &mut b[..n]) == n).then(|| u64::from_le_bytes(b))
    }

    /// What a handle stands for. Asks Windows, so only for the value under the pointer.
    pub fn handle(&self, value: u64) -> Option<String> {
        self.session.filter(|_| self.view.stopped())?.handle(value)
    }

    /// The best name for an address inside code or a module.
    pub fn name(&self, va: u64) -> Option<String> {
        self.image.and_then(|i| i.locate(va)).or_else(|| self.view.module_at(va).map(|m| if va == m.base { m.name.clone() } else { format!("{}+{:X}", m.name, va - m.base) }))
    }

    /// The variable of the call that is shown which lies at an address, such as `hero`, or a part of one.
    pub fn variable(&self, va: u64) -> Option<String> {
        source::values::Here::new(self.doc?, self.moment?)?.lying(va)
    }

    /// Such as `main.cpp:42`, for the call `n` that is at `ip`.
    pub fn line(&self, ip: u64, n: usize) -> Option<String> {
        // A caller is at the instruction before the one it goes on with.
        source::line_at(self.doc?, ip.wrapping_sub((n > 0) as u64)).map(|l| l.short())
    }

    /// The function that a slot of the stack belongs to, and how far the slot is from the stack pointer
    /// that this began with. Above the return address it is a parameter of the function that was called,
    /// for as many as it has room for in any case, and below that something of the caller.
    pub fn home(&self, va: u64) -> Option<(u64, i32)> {
        let (frames, ptr) = (&self.view.frames, self.view.arch.ptr_size() as u64);
        // Where call `n` has its return address.
        let back = |n: usize| {
            let (f, up) = (frames.get(n)?, frames.get(n + 1)?.sp.wrapping_sub(ptr));
            // A 32-bit function may take its arguments with it, so there it is further down.
            if ptr == 8 { Some(up) } else { (0..=16).map(|k| up.wrapping_sub(k * ptr)).take_while(|at| *at >= f.sp).find(|at| self.pointer(*at) == Some(f.ret)) }
        };
        let of = |n: usize| {
            // A caller is at the instruction before the one it goes on with.
            let (start, _) = self.image?.named_before(frames.get(n)?.ip - (n > 0) as u64)?;
            Some((*start, i32::try_from(va.wrapping_sub(back(n)?) as i64).ok()?))
        };
        let n = frames.partition_point(|f| f.sp <= va).checked_sub(1)?;
        let own = of(n);
        // Parameters of the one it called, unless that has taken them with it, or this is from its own
        // return address on.
        let called = n.checked_sub(1).filter(|c| back(*c) == Some(frames[n].sp.wrapping_sub(ptr))).and_then(of).filter(|_| own.is_none_or(|o| o.1 < 0));
        let named = |h: &(u64, i32)| self.slot(*h).is_some();
        called.filter(named).or(own.filter(named)).or(called.filter(|h| h.1 <= 4 * ptr as i32)).or(own).filter(|h| h.1 != 0)
    }

    /// Name and type of the slot at a `home`.
    pub fn slot(&self, (function, at): (u64, i32)) -> Option<(String, String)> {
        self.ev?.slot(function, at)
    }

    /// Text starting at `va`, in either of the encodings Windows uses.
    pub fn text(&self, va: u64) -> Option<String> {
        let read = |long| text(&|va, out| self.read(va, out), va, long);
        let (s, more) = read(LONG)?;
        // More of the memory is only asked for where the text goes on, since not all of it may be there yet.
        let (s, more) = if more { read(crate::re::phrase::WHOLE).unwrap_or((s, more)) } else { (s, more) };
        Some(format!("\"{}{}\"", s.replace(['\t', '\n', '\r'], " "), if more { "…" } else { "" }))
    }

    pub fn describe(&self, value: u64) -> Option<Hint> {
        let hint = |text, kind| Some(Hint { text, kind });
        if value < 0x1_0000 {
            return match value {
                0..10 => None,
                0x21..0x7F => hint(format!("{value} '{}'", value as u8 as char), Kind::Number),
                _ => hint(value.to_string(), Kind::Number),
            };
        }
        if let Some(n) = self.image.and_then(|i| i.name_at(value)) {
            return hint(n.into(), Kind::Name);
        }
        let region = region_at(self.view, value)?;
        if region.exec {
            return self.name(value).and_then(|n| hint(n, Kind::Name));
        }
        if let Some(t) = self.text(value) {
            return hint(t, Kind::Text);
        }
        // One step further: what a pointer to a pointer leads to.
        if let Some(p) = self.pointer(value).filter(|p| *p >= 0x1_0000) {
            let onward = self.image.and_then(|i| i.name_at(p)).map(str::to_string).or_else(|| {
                let r = region_at(self.view, p)?;
                if r.exec { self.name(p) } else { self.text(p) }
            });
            if let Some(o) = onward {
                return hint(format!("→ {o}"), Kind::Pointee);
            }
            if region_at(self.view, p).is_some() && self.view.module_at(value).is_none() {
                return hint(format!("→ {p:X}"), Kind::Pointee);
            }
        }
        self.name(value).and_then(|n| hint(n, Kind::Name))
    }
}

/// What typed text means as a value of `size` bytes: any question that has a number for an answer.
pub fn parse(text: &str, size: u8, view: &View) -> Result<u128, String> {
    let bits = (size as u32 * 8).clamp(1, 128);
    let mask = u128::MAX >> (128 - bits);
    // `-1` is as wide as what it is written to.
    let (minus, text) = text.trim().strip_prefix('-').map_or((false, text), |t| (true, t));
    let ask = Ask::parse(text, view.arch.ptr_size() as u32 * 8).map_err(|e| e.text)?;
    let v = match ask.value(&Registers(view))? {
        Value::Number { v, .. } => v,
        _ => return Err("Not a number".into()),
    };
    // A register that is wider is cut, a number is not.
    if v > mask && !view.registers.iter().any(|r| r.name.eq_ignore_ascii_case(text.trim())) {
        return Err(if size == 0 { "Only 0 or 1".into() } else { format!("Too big for {size} bytes") });
    }
    Ok(if minus { v.wrapping_neg() } else { v } & mask)
}

struct Registers<'a>(&'a View);
impl Scope for Registers<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        let r = self.0.registers.iter().find(|r| r.name == name)?;
        Some(Value::Number { v: r.value, bytes: r.size })
    }
    fn read(&self, _: u64, _: &mut [u8]) -> usize {
        0
    }
    fn call(&self, _: &Func, _: &Value) -> Option<Value> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dbg::{Group, Module, RegionKind, Register},
        re::image::{Arch, Symbol},
    };

    struct Fake(Vec<(u64, Vec<u8>)>);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let Some((at, data)) = self.0.iter().find(|(at, d)| (*at..at + d.len() as u64).contains(&va)) else { return 0 };
            let d = &data[(va - at) as usize..];
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            n
        }
    }

    fn view() -> View {
        let region = |s: u64, e: u64, kind: RegionKind, exec: bool| Region { range: s..e, kind, read: true, write: !exec, exec, guard: false };
        View {
            regions: vec![region(0x20000, 0x21000, RegionKind::Heap, false), region(0x40_1000, 0x40_2000, RegionKind::Image, true)].into(),
            modules: vec![Module { name: "demo.exe".into(), path: "".into(), base: 0x40_0000, size: 0x3000, build: None }].into(),
            registers: vec![Register { name: "rax", group: Group::General, value: 0x1234, size: 8, changed: false }],
            ..Default::default()
        }
    }

    #[test]
    fn values_get_the_most_telling_description() {
        let v = view();
        let mut heap = b"Hello, world\0\0\0\0H\0i\0 \0a\0l\0l\0\0\0\0\0".to_vec();
        heap.resize(0x40, 0);
        heap.extend(0x2_0000u64.to_le_bytes());
        heap.extend(0x40_1010u64.to_le_bytes());
        heap.extend(0x2_0048u64.to_le_bytes());
        heap.resize(0x1000, 0xCC);
        let m = Fake(vec![(0x20000, heap)]);
        let e = Eyes { view: &v, image: None, doc: None, moment: None, ev: None, memory: Some(&m), bytes: None, session: None, locked: "", missing: "" };
        let say = |x| e.describe(x).map(|h| h.text);
        assert_eq!(say(0), None);
        assert_eq!(say(72).unwrap(), "72 'H'");
        assert_eq!(say(0x400).unwrap(), "1024");
        assert_eq!(say(0x20000).unwrap(), "\"Hello, world\"");
        assert_eq!(say(0x20010).unwrap(), "\"Hi all\"");
        assert_eq!(say(0x20040).unwrap(), "→ \"Hello, world\"");
        assert_eq!(say(0x20048).unwrap(), "→ demo.exe+1010");
        assert_eq!(say(0x20050).unwrap(), "→ 20048");
        assert_eq!(say(0x40_1010).unwrap(), "demo.exe+1010");
        assert_eq!(say(0x2_0100), None, "nothing to say about noise");
        assert_eq!(say(0x9999_0000), None);
    }

    /// `inner` takes its two arguments with it when it returns, `outer` leaves its one to the caller.
    #[test]
    fn slots_of_32_bit_functions() {
        let symbol = |name: &str, va| Symbol { name: name.into(), va, ..Default::default() };
        let image = Image::live(Arch::X86, 0, None, vec![], vec![]).with_symbols(vec![symbol("inner", 0x40_1000), symbol("outer", 0x40_2000), symbol("main", 0x40_3000)]);
        let frame = |ip, sp, ret| crate::dbg::Frame { ip, sp, ret, ..Default::default() };
        let v = View { arch: Arch::X86, frames: vec![frame(0x40_1010, 0x2_0000, 0x40_2020), frame(0x40_2020, 0x2_0014, 0x40_3030), frame(0x40_3030, 0x2_0024, 0)], ..view() };
        let words: [u32; 10] = [1, 2, 0x40_2020, 5, 6, 7, 8, 9, 0x40_3030, 11];
        let m = Fake(vec![(0x2_0000, words.iter().flat_map(|w| w.to_le_bytes()).collect())]);
        let e = Eyes { view: &v, image: Some(&image), doc: None, moment: None, ev: None, memory: Some(&m), bytes: None, session: None, locked: "", missing: "" };
        let (inner, outer) = (0x40_1000, 0x40_2000);
        let homes: Vec<_> = (0..10).map(|i| e.home(0x2_0000 + i * 4)).collect();
        let of = |f, at| Some((f, at));
        assert_eq!(homes, [of(inner, -8), of(inner, -4), None, of(inner, 4), of(inner, 8), of(outer, -12), of(outer, -8), of(outer, -4), None, of(outer, 4)]);
    }

    #[test]
    fn typed_values() {
        let v = view();
        assert_eq!(parse("0x10", 8, &v), Ok(16));
        assert_eq!(parse("ff", 8, &v), Ok(255));
        assert_eq!(parse("#10", 8, &v), Ok(10));
        assert_eq!(parse("-1", 4, &v), Ok(0xFFFF_FFFF));
        assert_eq!(parse("RAX", 8, &v), Ok(0x1234));
        assert_eq!(parse("7FF6`00001000", 8, &v), Ok(0x7FF6_0000_1000));
        assert!(parse("1_0000_0000", 4, &v).is_err());
        assert!(parse("zz", 8, &v).is_err());
        assert!(parse(" ", 8, &v).is_err());
        assert_eq!(parse("ffffffffffffffffffffffffffffffff", 16, &v), Ok(u128::MAX));
    }
}
