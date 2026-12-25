//! What a question in the language of `core/ask.rs` can look at while the program is held, and the
//! places of breakpoints, which can be such questions.
use super::{cpu::Cpu, engine::Engine, facts::behind_call, memory::Remote};
use crate::{
    core::ask::{Func, Scope, Value},
    dbg::{Memory, Module, Place, story},
};
use std::{cell::{Cell, RefCell}, time::Instant};

impl Engine {
    /// Ask something of a thread that stands still, on behalf of a breakpoint with so many hits. `None`
    /// if the thread is gone.
    pub fn ask<T>(&mut self, tid: u32, hits: Option<u64>, f: impl FnOnce(&dyn Scope) -> T) -> Option<T> {
        let cpu = self.cpu(tid)?;
        let i = self.threads.iter().position(|t| t.id == tid)?;
        // `error` of a 32-bit thread lies in a block that nobody has looked for before the first stop.
        self.place_thread(i);
        let t = &self.threads[i];
        let remote = &self.shared.remote;
        let (view, modules) = (&self.view, &self.view.modules);
        let kept = |va: u64, out: &mut [u8]| {
            let piece = t.kept.as_ref().and_then(|(_, sp, stack)| stack.get(usize::try_from(va.checked_sub(*sp)?).ok()?..)).unwrap_or_default();
            let n = piece.len().min(out.len());
            out[..n].copy_from_slice(&piece[..n]);
            n
        };
        let before = t.kept.as_ref().map(|k| Here { cpu: &k.0, read: &kept, modules, hits: None, thread: tid, teb: t.teb, said: None, caller: &|| None, before: None });
        // Others may run while no event is waiting, and must not find a covered page open.
        let now = |va: u64, out: &mut [u8]| if self.pending.is_some() { remote.peek(va, out) } else { remote.read(va, out) };
        // Following the stack takes a while, so only who asks for it gets it.
        let unwinder = RefCell::new(&mut self.unwinder);
        let caller = || story::caller(view, &unwinder.borrow_mut().walk(remote, modules, &cpu));
        Some(f(&Here { cpu: &cpu, read: &now, modules, hits, thread: tid, teb: t.teb, said: self.said.as_deref(), caller: &caller, before: before.as_ref() }))
    }

    /// Where the breakpoint at this index is now, and what is wrong with its place.
    pub fn place_of(&mut self, i: usize) -> (Option<u64>, String) {
        let wow = self.wow();
        let p = &self.points[i];
        let found = match p.spec.place.clone() {
            Place::Address(a) => Ok(Some(a)),
            Place::Module(name, rva) => Ok(self.view.modules.iter().find(|m| m.name.eq_ignore_ascii_case(&name)).and_then(|m| m.base.checked_add(rva))),
            Place::Export(module, name) => self.export(&module, &name),
            Place::Path(_) => p.path().cloned().map_or(Ok(None), |a| {
                let tid = if self.still { self.view.thread } else { self.pending.unwrap_or(self.main) };
                self.holding(tid, |e| e.ask(tid, None, |s| a.value(s))).map(address).transpose()
            }),
            Place::Anywhere => Ok(None),
        };
        fits(found, wow)
    }

    /// Places that depend on registers and memory can be elsewhere at every stop.
    pub fn follow_paths(&mut self) {
        let paths: Vec<usize> = (0..self.points.len()).filter(|i| self.points[*i].path().is_some()).collect();
        let moved = paths.into_iter().any(|i| {
            let (address, trouble) = self.place_of(i);
            let p = &self.points[i];
            address != p.address || address.is_none() && trouble != p.trouble
        });
        if moved {
            self.points_changed();
        }
    }

    /// The same while the program runs. Paths that begin at a register stay where they were at the last
    /// stop, for the register means something else by now.
    pub fn follow_pointers(&mut self) {
        self.followed = Instant::now();
        let wow = self.wow();
        let s = Memories { remote: &self.shared.remote, modules: &self.view.modules, unknown: Cell::new(false) };
        let mut moved = false;
        for p in &mut self.points {
            s.unknown.set(false);
            let Some(found) = p.path().map(|a| a.value(&s)).filter(|_| !s.unknown.get()) else { continue };
            let (at, trouble) = fits(address(found).map(Some), wow);
            if at != p.address || at.is_none() && trouble != p.trouble {
                (p.address, p.trouble) = (at, trouble);
                moved = true;
            }
        }
        if moved && !self.closing() {
            self.points_moved();
        }
    }
}

fn address(found: Result<Value, String>) -> Result<u64, String> {
    let Value::Number { v, .. } = found? else { return Err("This is not an address".into()) };
    u64::try_from(v).map_err(|_| "This is not an address".into())
}

/// The place if the program can have it, or else what is wrong with it.
fn fits(found: Result<Option<u64>, String>, wow: bool) -> (Option<u64>, String) {
    match found {
        Ok(Some(a)) if wow && a > u32::MAX as u64 => (None, "A 32-bit program has no such address".into()),
        Ok(a) => (a, String::new()),
        Err(e) => (None, e),
    }
}

/// What can be looked at without holding a thread.
struct Memories<'a> {
    remote: &'a Remote,
    modules: &'a [Module],
    /// Something was asked for that only a thread knows, such as a register.
    unknown: Cell<bool>,
}

impl Scope for Memories<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        let m = self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name));
        self.unknown.set(self.unknown.get() || m.is_none());
        m.map(|m| Value::Number { v: m.base.into(), bytes: 8 })
    }

    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        self.remote.read(va, out)
    }

    fn call(&self, _: &Func, _: &Value) -> Option<Value> {
        None
    }
}

/// One thread at one place.
struct Here<'a> {
    cpu: &'a Cpu,
    read: &'a dyn Fn(u64, &mut [u8]) -> usize,
    modules: &'a [Module],
    /// Of the breakpoint that asks.
    hits: Option<u64>,
    thread: u32,
    teb: u64,
    caller: &'a dyn Fn() -> Option<u64>,
    /// The text of the event that asks.
    said: Option<&'a str>,
    /// The thread's last stop, which knows its registers and a piece of its stack.
    before: Option<&'a Here<'a>>,
}

impl Scope for Here<'_> {
    fn name(&self, name: &str) -> Option<Value> {
        let name = name.to_ascii_lowercase();
        let size = self.cpu.arch().ptr_size();
        let number = |v: u64, bytes: u8| Some(Value::Number { v: v.into(), bytes });
        if let Some((v, bytes)) = self.cpu.value(&name) {
            return number(v, bytes);
        }
        match name.as_str() {
            "hits" => return number(self.hits?, 8),
            "thread" => return number(self.thread.into(), 4),
            "caller" => return (self.caller)().map_or(Some(Value::Nothing), |at| number(at, size as u8)),
            "teb" => return number(self.teb, size as u8),
            "peb" => {
                let mut b = [0; 8];
                let n = size as usize;
                return ((self.read)(self.teb + 12 * n as u64, &mut b[..n]) == n).then(|| Value::Number { v: u64::from_le_bytes(b).into(), bytes: size as u8 });
            }
            "said" => return Some(self.said.map_or(Value::Nothing, |t| Value::Text(t.into()))),
            "result" if !behind_call(self.read, self.cpu.ip(), size as u32 * 8) => return Some(Value::Nothing),
            "result" => return number(self.cpu.gpr(0), size as u8),
            "error" => {
                let mut b = [0; 4];
                let at = self.teb + if size == 8 { 0x68 } else { 0x34 };
                return ((self.read)(at, &mut b) == 4).then_some(Value::Number { v: u32::from_le_bytes(b).into(), bytes: 4 });
            }
            _ => {}
        }
        if let Some(m) = self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(&name)) {
            return number(m.base, size as u8);
        }
        self.cpu.list(None).into_iter().find(|r| r.name == name).map(|r| Value::Number { v: r.value, bytes: r.size })
    }

    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        (self.read)(va, out)
    }

    fn call(&self, what: &Func, x: &Value) -> Option<Value> {
        match (what, x) {
            (Func::Module, Value::Number { v, .. }) => {
                let va = u64::try_from(*v).ok();
                let m = va.and_then(|va| self.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size)));
                Some(m.map_or(Value::Nothing, |m| Value::Text(m.name.clone())))
            }
            _ => None,
        }
    }

    fn before(&self) -> Option<&dyn Scope> {
        self.before.map(|b| b as &dyn Scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::ask::Ask, re::image::Arch};

    #[test]
    fn every_register_can_be_asked() {
        for arch in [Arch::X64, Arch::X86] {
            let wide = arch == Arch::X64;
            let mut cpu = Cpu::blank(arch);
            for (i, r) in ["ax", "cx", "dx", "bx", "sp", "bp", "si", "di"].into_iter().enumerate() {
                cpu.set(&format!("{}{r}", if wide { 'r' } else { 'e' }), (0x1122_3344_5566_7788 + i as u64 * 0x101).into()).unwrap();
            }
            cpu.set("xmm3", u128::MAX - 5).unwrap();
            cpu.set("zf", 1).unwrap();
            let here = Here { cpu: &cpu, read: &|_, _| 0, modules: &[], hits: Some(10), thread: 1, teb: 0, said: None, caller: &|| None, before: None };
            let holds = |text: String| Ask::parse(&text, arch.ptr_size() as u32 * 8).unwrap().holds(&here).map_err(|e| e.to_string());
            for r in cpu.list(None) {
                assert_eq!(holds(format!("{} == {:X}", r.name, r.value)), Ok(true), "{}", r.name);
            }
            let parts = ["eax", "ax", "ah", "al", "dh", "sp", "di", "eip", "eflags"].into_iter().chain(["sil", "r8d", "r9w", "r15b", "rflags"].into_iter().filter(|_| wide));
            for r in parts {
                assert_eq!(holds(format!("{r} == {:X}", cpu.value(r).unwrap().0)), Ok(true), "{r}");
            }
            assert_eq!(holds("hits == 0n10 && zf && !cf".into()), Ok(true));
            assert_eq!(holds("[1]".into()), Err("The memory at 1 cannot be read".into()));
        }
    }
}
