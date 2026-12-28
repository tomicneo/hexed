//! One function through Ghidra's decompiler. Everything is made anew for each, which takes two
//! milliseconds: so the text never depends on what was looked at before, and nothing piles up.
use super::{helper::Line, infer::{Found, Inferred, infer}, print, runtime, signs, wire::*, *};
use ghidra_decompiler::{
    action::{ActionGroupList, BREAK_START, Rule, RuleBase},
    address::{Address, Range, RangeList},
    architecture::Architecture,
    comment::Comment,
    coreaction::ActionDeadCode,
    database::{Database, EntryId, ScopeId, SymbolId},
    error::{Error, Result as Made},
    fspec::{FuncProto, PrototypePieces},
    funcdata::Funcdata,
    loadimage::LoadImage,
    marshal::XmlDecode,
    op::{OpId, PcodeOp},
    opcodes::OpCode,
    oplist::LinkedNode,
    overrides::OverrideRecord,
    pcodeinject::{CALLFIXUP_TYPE, decode_inject_in},
    pcoderaw::VarnodeData,
    sleigh_arch::{SleighArchitecture, SleighArchitectureHooks},
    ruleaction::RulePropagateCopy,
    space::SpaceType,
    translate::PcodeEmit,
    types::{TypeFactory, TypeId},
    varnode::{Varnode, VarnodeId},
    xml::{DocumentStorage, a_v, xml_tree},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard},
};

/// Names as Ghidra has them, which `types::parse` reads too.
const CORE: &str = r#"<coretypes><void/>
<type name="bool" size="1" metatype="bool" core="true"/>
<type name="undefined" size="1" metatype="unknown" core="true"/><type name="undefined2" size="2" metatype="unknown" core="true"/>
<type name="undefined3" size="3" metatype="unknown" core="true"/><type name="undefined4" size="4" metatype="unknown" core="true"/>
<type name="undefined5" size="5" metatype="unknown" core="true"/><type name="undefined6" size="6" metatype="unknown" core="true"/>
<type name="undefined7" size="7" metatype="unknown" core="true"/><type name="undefined8" size="8" metatype="unknown" core="true"/>
<type name="byte" size="1" metatype="uint" core="true"/><type name="ushort" size="2" metatype="uint" core="true"/>
<type name="uint" size="4" metatype="uint" core="true"/><type name="ulonglong" size="8" metatype="uint" core="true"/>
<type name="sbyte" size="1" metatype="int" core="true"/><type name="short" size="2" metatype="int" core="true"/>
<type name="int" size="4" metatype="int" core="true"/><type name="longlong" size="8" metatype="int" core="true"/>
<type name="float" size="4" metatype="float" core="true"/><type name="double" size="8" metatype="float" core="true"/>
<type name="float10" size="10" metatype="float" core="true"/><type name="float16" size="16" metatype="float" core="true"/>
<type name="code" size="1" metatype="code" core="true"/><type name="char" size="1" metatype="int" char="true" core="true"/>
<type name="wchar_t" size="2" metatype="int" utf="true" core="true"/><type name="char32_t" size="4" metatype="int" utf="true" core="true"/>
</coretypes>"#;

/// Types that types lead to are read in up to this distance; what is further away stays a name.
const FAR: u32 = 4;
/// And up to so many.
const MANY: usize = 2000;
/// Bytes asked for at once.
const PAGE: u64 = 4096;

pub fn decompile(order: &Order, line: &Arc<Line>) -> Result<Pseudo, String> {
    let world = Arc::new(World { line: line.clone(), layout: order.layout.clone(), pages: Mutex::default() });
    let done = catch_unwind(AssertUnwindSafe(|| work(order, world)));
    done.unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().map(|s| s.as_str()).or(panic.downcast_ref::<&str>().copied());
        Err(Error::Lowlevel(format!("the decompiler failed ({})", text.unwrap_or("for no known reason"))))
    })
    .map_err(|e| {
        let text = e.explain();
        if text.contains("Flow exceeded maximum") {
            format!("The function is longer than {} instructions.", order.instructions)
        } else if text.contains("Bad instruction count exceeded") {
            "No C for this function: most of it is not code.".into()
        } else {
            format!("No C for this function: {}.", text.trim_end_matches('.'))
        }
    })
}

/// The image, as far as it was asked for.
struct World {
    line: Arc<Line>,
    layout: Layout,
    pages: Mutex<HashMap<u64, Vec<u8>>>,
}

impl World {
    fn read(&self, va: u64, out: &mut [u8]) -> usize {
        let mut pages = self.pages.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = 0;
        while n < out.len() {
            let Some(at) = va.checked_add(n as u64) else { break };
            let page = pages.entry(at / PAGE).or_insert_with(|| self.page(at & !(PAGE - 1)));
            let rest = page.get((at % PAGE) as usize..).unwrap_or(&[]);
            let take = rest.len().min(out.len() - n);
            out[n..n + take].copy_from_slice(&rest[..take]);
            n += take;
            if take == 0 {
                break;
            }
        }
        n
    }

    /// What there is of a page from its first byte on. Sections need not begin with one.
    fn page(&self, va: u64) -> Vec<u8> {
        let starts = self.layout.sections.iter().map(|s| s.0.start).filter(|s| (va..va + PAGE).contains(s)).min();
        let whole = self.line.bytes(va, PAGE as u32);
        match starts {
            Some(start) if whole.is_empty() => {
                let gap = start - va;
                let mut page = vec![0; gap as usize];
                page.extend(self.line.bytes(start, (PAGE - gap) as u32));
                page
            }
            _ => whole,
        }
    }

    fn holds(&self, va: u64) -> bool {
        self.layout.sections.iter().any(|s| s.0.contains(&va))
    }
}

impl LoadImage for World {
    fn get_file_name(&self) -> &str {
        ""
    }

    fn load_fill(&self, out: &mut [u8], at: &Address) -> Made<()> {
        out.fill(0);
        match self.holds(at.get_offset()) && self.read(at.get_offset(), out) > 0 {
            true => Ok(()),
            // So much is only asked for to read an instruction. Without one the text ends there, and
            // the rest of the function need not be lost.
            false if out.len() == 16 => Err(Error::BadData("nothing".into())),
            false => Err(Error::DataUnavail(format!("there are no bytes at {:X}", at.get_offset()))),
        }
    }

    fn get_arch_type(&self) -> String {
        String::new()
    }

    fn adjust_vma(&mut self, _: i64) {}
}

struct Builder {
    sleigh: SleighArchitecture,
    world: Arc<World>,
}

impl SleighArchitectureHooks for Builder {
    fn sleigh(&self) -> &SleighArchitecture {
        &self.sleigh
    }

    fn build_loader(&self, glb: &mut Architecture, _: &mut DocumentStorage) -> Made<()> {
        self.sleigh.collect_spec_files();
        glb.loader = Some(self.world.clone());
        Ok(())
    }
}

fn architecture(world: &Arc<World>, names: &Shared) -> Made<Box<Architecture>> {
    let cpu = world.layout.cpu.ok_or(Error::Lowlevel("the processor is not one that the decompiler knows".into()))?;
    let (language, other) = match cpu {
        Cpu::X64 => ("x86:LE:64:default", "gcc"),
        Cpu::X86 => ("x86:LE:32:default", "gcc"),
        Cpu::Arm64 => ("AARCH64:LE:64:v8A", "default"),
        Cpu::Arm => ("ARM:LE:32:v8", "default"),
        Cpu::Thumb => ("ARM:LE:32:v8T", "default"),
    };
    let target = format!("{language}:{}", if world.layout.windows { "windows" } else { other });
    let mut glb = Box::new(Architecture::new());
    glb.builder = Some(Arc::new(Builder { sleigh: SleighArchitecture::new("", &target, None), world: world.clone() }));
    glb.extra_pool_rules.push(Box::new(Look::new("analysis", names)));
    let mut store = DocumentStorage::new();
    let core = store.parse_document(CORE.as_bytes())?;
    store.register_tag(core.get_root());
    glb.init(&mut store)?;
    let mut constant = RangeList::new();
    if let Some(ram) = glb.manager.get_default_data_space() {
        for (range, _) in world.layout.sections.iter().filter(|s| !s.1 && !s.0.is_empty()) {
            constant.insert_range(&ram, range.start, range.end - 1);
        }
    }
    // The usual one of Ghidra is not the usual one of compilers.
    if let Some(usual) = glb.defaultfp.filter(|_| cpu == Cpu::X86) {
        glb.proto_models[usual].set_print_in_decl(true);
    }
    let manager = glb.manager.clone();
    for range in constant.iter() {
        glb.symboltab_mut()?.set_property_range(Varnode::READONLY, range, &manager);
    }
    glb.readonlypropagate = true;
    Ok(glb)
}

/// Rounds with more types that were worked out in the one before.
const ROUNDS: usize = 4;

fn work(order: &Order, world: Arc<World>) -> Made<Pseudo> {
    let mut frame: Frame = world.line.ask(Say::Frame(order.function));
    let mut done = round(order, &world, &frame, false)?;
    let told = frame.proto.is_some();
    let said: Vec<Storage> = frame.vars.iter().map(|v| v.storage.clone()).collect();
    let mut guessed: Vec<Storage> = vec![];
    // Values that were put on the stack and taken from there again have left the text by now. For
    // those with a type it is easier to read with them.
    if done.found.is_some() {
        done.found = round(order, &world, &frame, true)?.found;
    }
    for _ in 0..ROUNDS {
        let new = frame.learn(done.found.take().unwrap_or_default().variables, &done.proto);
        if new.is_empty() {
            break;
        }
        // What does not fit is worth less than the text there is.
        let Ok(more) = round(order, &world, &frame, false) else { break };
        guessed.extend(new);
        done = more;
    }
    for v in &mut done.text.variables {
        v.guess = !v.storage.as_ref().is_some_and(|s| said.contains(s)) && (v.guess || v.storage.as_ref().is_some_and(|s| guessed.contains(s) || !told && matches!(s, Storage::Register(_, 0) | Storage::Stack(1..))));
    }
    Ok(done.text)
}

impl Frame {
    /// Takes what was found out, without a word against what was known. Returns what is new.
    fn learn(&mut self, found: Vec<Found>, now: &Proto) -> Vec<Storage> {
        let mut new = vec![];
        let mut used: BTreeSet<String> = self.vars.iter().map(|v| v.name.clone()).chain(self.proto.iter().flat_map(|p| &p.params).map(|p| p.0.clone())).collect();
        let mut free = |name: &str| (1..).map(|n| if n == 1 { name.to_string() } else { format!("{name}{n}") }).find(|n| used.insert(n.clone())).unwrap_or_default();
        // Without a register for the first, only who takes the arguments away is left to tell.
        let call = now.call.or(self.habit.map(|h| if h.pops > 0 { Call::Stdcall } else { Call::Cdecl }));
        let mut proto = self.proto.is_none().then(|| Proto { call, ..now.clone() });
        for Found { local, param } in found {
            match (param, &mut proto) {
                (Some(n), Some(proto)) if n < proto.params.len() => {
                    let (name, ty) = &mut proto.params[n];
                    (*name, *ty) = (free(&local.name), local.ty.unwrap_or(std::mem::take(ty)));
                }
                (Some(_), _) => continue,
                (None, _) if let Some(v) = self.vars.iter_mut().find(|v| v.storage == local.storage) => match local.ty.filter(|_| v.ty.is_none()) {
                    None => continue,
                    ty => v.ty = ty,
                },
                (None, _) => self.vars.push(Local { name: free(&local.name), storage: local.storage.clone(), ty: local.ty }),
            }
            new.push(local.storage);
        }
        // What was seen while it ran says something of the rest.
        let seen = self.guess.take().filter(|_| proto.is_some()).unwrap_or_default();
        for ((name, ty), seen) in proto.iter_mut().flat_map(|p| &mut p.params).zip(seen.params) {
            if matches!(ty, Ty::Int(4 | 8) | Ty::Uint(4 | 8) | Ty::Bytes(_)) && !matches!(seen.1, Ty::Bytes(_)) && *ty != seen.1 {
                *ty = seen.1;
                new.push(Storage::Register(std::mem::take(name), 0));
                *name = free(&seen.0);
            }
        }
        if !new.is_empty() {
            self.proto = self.proto.take().or(proto);
        }
        new
    }
}

/// What came of one round.
struct Round {
    text: Pseudo,
    /// `None` if there was nothing to go by.
    found: Option<Inferred>,
    /// As far as the decompiler can tell.
    proto: Proto,
}

/// `whole` keeps all that is put on the stack.
fn round(order: &Order, world: &Arc<World>, frame: &Frame, whole: bool) -> Made<Round> {
    let world = world.clone();
    let shared: Shared = Arc::new(Mutex::new(Names::new(world.clone(), whole)));
    let mut glb = architecture(&world, &shared)?;
    let glb = &mut *glb;
    glb.max_instructions = order.instructions;
    let mut names = held(&shared);
    let entry = names.address(glb, order.function)?;
    if !world.holds(order.function) || world.read(order.function, &mut [0]) == 0 {
        return Err(Error::Lowlevel(format!("there are no bytes at {:X}", order.function)));
    }
    names.look(glb, &[order.function])?;
    let global = glb.symboltab_ref()?.get_global_scope().ok_or(Error::Lowlevel("no scope".into()))?;
    let function = match glb.symboltab_ref()?.scope_query_function(global, &entry) {
        Some(f) => f,
        None => {
            // As it is called where others call it.
            let (name, _): (String, Function) = world.line.ask(Say::Called(order.function));
            Database::scope_add_function(glb, global, &entry, &name)?
        }
    };
    match (&frame.proto, frame.habit) {
        (Some(proto), _) => names.proto(glb, function, proto)?,
        (_, Some(habit)) => names.habit(glb, function, habit)?,
        _ => {}
    }
    // Jumps through tables are worked out on the way, for which `Look` needs the names.
    drop(names);
    let mut seen = glb.with_function(function, |f, glb| scan(f, glb))?;
    let mut names = held(&shared);
    names.widths = seen.places.iter().filter(|p| *p.1 > 0).map(|p| (*p.0, *p.1)).collect();
    names.look(glb, &seen.places.keys().copied().collect::<Vec<_>>())?;
    for to in seen.calls.iter().filter_map(|c| c.2).filter(|&to| world.holds(to)) {
        let at = names.address(glb, to)?;
        if glb.symboltab_ref()?.scope_query_container(global, &at, 1, &Address::invalid()).is_none() {
            let (name, what): (String, Function) = world.line.ask(Say::Called(to));
            names.function(glb, global, &at, &name, what)?;
        }
    }
    // A jump to another function is a call and a return.
    seen.jumps.retain(|j| j.1 != order.function && names.functions.contains(&j.1));
    // A call with nothing or only a trap behind it does not return.
    seen.calls.retain(|c| names.functions.contains(&c.1) && c.1 != order.function || world.layout.cpu.is_some_and(Cpu::is_x86) && world.byte(c.1) == Some(0xCC));
    for (at, _, to) in std::mem::take(&mut seen.calls) {
        let to = to.and_then(|to| glb.symboltab_ref().ok()?.scope_query_function(global, &names.address(glb, to).ok()?));
        match to {
            Some(to) => {
                if let Some(f) = Database::symbol_get_function(glb, to)? {
                    f.get_func_proto_mut().set_no_return(true);
                }
            }
            None => seen.jumps.push((at, 0)),
        }
    }
    for (at, note) in &frame.notes {
        let (at, note) = (names.address(glb, *at)?, note.replace("*/", "* /"));
        if let Some(comments) = &mut glb.commentdb {
            comments.add_comment(Comment::USER2, &entry, &at, &note);
        }
    }
    let calls: Vec<(Address, Box<FuncProto>)> = frame.calls.iter().filter_map(|(at, proto)| Some((names.address(glb, *at).ok()?, names.call(glb, proto).ok()?))).collect();
    let (typed, named): (Vec<_>, Vec<_>) = frame.vars.iter().partition(|v| v.ty.is_some());
    glb.with_function(function, |f, glb| {
        for (at, _) in &seen.jumps {
            f.get_override().insert_flow_override(&names.address(glb, *at)?, OverrideRecord::CALLRETURN_NAME)?;
        }
        for (at, proto) in calls {
            f.get_override().insert_proto_override(&at, proto);
        }
        let scope = f.get_scope_local().ok_or(Error::Lowlevel("no scope".into()))?;
        for var in typed {
            // One that cannot be is worth less than the function.
            match (names.local(glb, scope, var), &var.storage) {
                (Ok(size), Storage::Stack(at @ ..0)) => _ = names.kept.insert((*at, size)),
                (Ok(_), Storage::Register(_, from)) if matches!(var.ty, Some(Ty::Pointer(_))) => {
                    names.sums.extend(print::address_of(glb, &var.storage).map(|at| (at.0.get_offset(), *from)));
                }
                _ => {}
            }
        }
        let keep = names.keeps();
        drop(names);
        glb.with_current_action(|action, glb| {
            action.reset(f, glb);
            if keep {
                action.disable_rule("propagatecopy");
                action.set_break_point(BREAK_START, "assignhigh");
            }
            // Below 0 where it stops: variables are about to be made of values. It may begin anew.
            while action.perform(f, glb)? < 0 {
                let ops: Vec<OpId> = std::iter::successors(f.begin_op_alive(), |&op| f.op(op).links(PcodeOp::INSERT_LIST).next).collect();
                for op in ops {
                    if f.op(op).code() == OpCode::Cast {
                        f.op_set_opcode(op, OpCode::Copy, glb);
                    }
                }
            }
            Ok(())
        })?;
        for var in named {
            if let Some(symbol) = print::kept_in(glb, scope, &var.storage) {
                glb.symboltab_mut()?.scope_rename_symbol(scope, symbol, &var.name)?;
            }
        }
        let unsaid = |i| Some(f.call_spec(f.get_call_specs(i))).is_some_and(|c| c.get_entry_address().is_invalid() && !c.is_model_locked());
        if world.layout.cpu == Some(Cpu::X86) && (0..f.num_calls()).any(unsaid) && let Some(comments) = &mut glb.commentdb {
            comments.add_comment(Comment::USER2, &entry, &entry, "What calls through pointers take is a guess here, as 32-bit code does not say it.");
        }
        // What a helper of the compiler does is written out, so that its name says nothing more.
        if let Some(comments) = &mut glb.commentdb {
            let known = |c: &&Comment| c.get_text().split_once(" replaced with injection: ").is_some_and(|t| runtime::of(t.1).is_some());
            let known: Vec<_> = comments.function_comments(&entry).into_iter().filter(known).map(|c| c.key()).collect();
            known.iter().for_each(|c| comments.delete_comment(c));
        }
        let mut found = infer(f, glb, &held(&shared), frame)?;
        let fields = found.as_mut().map(|f| std::mem::take(&mut f.fields)).unwrap_or_default();
        let (proto, returns) = proto_of(f, glb)?;
        print::leave_out(f, glb, scope)?;
        signs::keep(f);
        let mut text = Pseudo { fields, returns, ..print::print(f, glb, &held(&shared), order.columns, order.boxes)? };
        // The addresses in remarks lead there.
        let lead = |text: &str, marks: &mut [Mark]| for m in marks.iter_mut().filter(|m| m.kind == Kind::Comment) {
            let word = text[m.range.start as usize..m.range.end as usize].trim_end_matches(['.', ',']);
            if let Some(va) = u64::from_str_radix(word, 16).ok().filter(|&va| word.len() > 4 && world.holds(va)) {
                m.means = Means::Constant(va);
            }
        };
        lead(&text.text, &mut text.marks);
        if let Some(Ok(b)) = &mut text.boxes {
            lead(&b.text, &mut b.marks);
        }
        Ok(Round { text, found, proto })
    })
}

/// What a function takes and returns as far as the decompiler has found out, and in which register it
/// returns that.
fn proto_of(f: &mut Funcdata, glb: &mut Architecture) -> Made<(Proto, Option<String>)> {
    // From its type follows the register for a value, also for one that is only used as a fraction.
    let stays = |register: &Option<String>, ty: Ty| match ty {
        Ty::Float(n) if register.as_deref().is_some_and(is_general) => Ty::Uint(n),
        ty => ty,
    };
    let (ret, more, count) = (f.get_func_proto().get_output_type(glb), f.get_func_proto().is_dotdotdot(), f.get_func_proto().num_params(glb));
    let returns = f.get_func_proto().get_output_ref().and_then(|p| print::register(glb, &p.get_address(glb), p.get_size(glb)));
    let narrow = glb.manager.get_default_data_space().is_some_and(|s| s.get_addr_size() == 4);
    let mut proto = Proto { ret: stays(&returns, print::back(glb.types_mut()?, ret)), more, ..Default::default() };
    for i in 0..count {
        let Some(p) = f.get_func_proto_mut().get_param(i, glb) else { break };
        let (name, ty, register) = (p.get_name(glb).to_string(), p.get_type(glb), print::register(glb, &p.get_address(glb), p.get_size(glb)));
        proto.call = match (i, register.as_deref(), proto.call) {
            (0, Some("ECX" | "CX" | "CL"), _) if narrow => Some(Call::Thiscall),
            (1, Some("EDX" | "DX" | "DL"), Some(Call::Thiscall)) => Some(Call::Fastcall),
            (_, _, call) => call,
        };
        proto.params.push((name, stays(&register, print::back(glb.types_mut()?, ty))));
    }
    Ok((proto, returns))
}

impl World {
    fn byte(&self, va: u64) -> Option<u8> {
        let mut b = [0];
        (self.read(va, &mut b) == 1).then_some(b[0])
    }
}

/// What a function leads to, before anything is known about it.
#[derive(Default)]
struct Seen {
    /// Addresses in its code, and how many bytes it takes from there, if it says.
    places: BTreeMap<u64, u8>,
    /// Where an unconditional jump is, and where it goes.
    jumps: Vec<(u64, u64)>,
    /// Where a call is, what comes behind it, and where it goes, if it says.
    calls: Vec<(u64, u64, Option<u64>)>,
}

fn scan(f: &mut Funcdata, glb: &mut Architecture) -> Made<Seen> {
    let ram = f.get_address().get_space().cloned();
    let (low, high) = (Address::from_parts(ram.clone(), 0), Address::from_parts(ram.clone(), ram.as_ref().map_or(u64::MAX, |r| r.get_highest())));
    f.follow_flow(&low, &high, glb)?;
    let mut seen = Seen::default();
    let mut op = f.begin_op_alive();
    while let Some(id) = op {
        let o = f.op(id);
        let at = o.get_addr().get_offset();
        let jumps = matches!(o.code(), OpCode::Branch | OpCode::Cbranch | OpCode::Call);
        for v in (jumps as i32..o.num_input()).map(|i| o.get_in(i)).chain(o.get_out()) {
            if let Some(to) = place(f, v) {
                let width = if f.vn(v).is_constant() { 0 } else { f.vn(v).get_size().clamp(0, 16) as u8 };
                let known = seen.places.entry(to).or_default();
                *known = width.max(*known);
            }
        }
        if o.code() == OpCode::Branch
            && let Some(to) = place(f, o.get_in(0)).filter(|_| !f.vn(o.get_in(0)).is_constant())
        {
            seen.places.entry(to).or_default();
            // A call to what is taken for a part of this function has become one too.
            let raw = Branches::of(glb, o.get_addr())?;
            if raw.always && !raw.sometimes {
                seen.jumps.push((at, to));
            }
        }
        op = o.links(PcodeOp::INSERT_LIST).next;
    }
    for i in 0..f.num_calls() {
        let call = f.call_spec(f.get_call_specs(i));
        let to = Some(call.get_entry_address()).filter(|to| !to.is_invalid()).map(|to| to.get_offset());
        if let Some(to) = to {
            seen.places.entry(to).or_default();
        }
        let at = f.op(call.get_op()).get_addr().clone();
        if let Some(Ok(n)) = glb.translate.as_ref().map(|t| t.instruction_length(&at))
            && !Branches::of(glb, &at)?.sometimes
        {
            let next = at.get_offset().wrapping_add(n as u64);
            seen.calls.push((at.get_offset(), next, to));
            seen.places.entry(next).or_default();
        }
    }
    glb.clear_analysis(f);
    Ok(seen)
}

/// Whether an instruction by itself is a jump.
#[derive(Default)]
struct Branches {
    always: bool,
    sometimes: bool,
}

impl Branches {
    fn of(glb: &Architecture, at: &Address) -> Made<Self> {
        let mut raw = Self::default();
        if let Some(t) = &glb.translate {
            t.one_instruction(&mut raw, at)?;
        }
        Ok(raw)
    }
}

impl PcodeEmit for Branches {
    fn dump(&mut self, _: &Address, code: OpCode, _: Option<&VarnodeData>, _: &[VarnodeData]) -> Made<()> {
        self.always |= code == OpCode::Branch;
        self.sometimes |= code == OpCode::Cbranch;
        Ok(())
    }
}

/// The address that a value is or is at.
fn place(f: &Funcdata, v: VarnodeId) -> Option<u64> {
    let v = f.vn(v);
    let space = v.get_space()?;
    (matches!(space.get_type(), SpaceType::Constant) || space.get_type() == SpaceType::Processor && space.get_name() == "ram").then(|| v.get_offset())
}

/// Tells the decompiler what hexed knows, when it comes across it.
pub struct Names {
    world: Arc<World>,
    asked: BTreeSet<u64>,
    functions: BTreeSet<u64>,
    /// How many bytes the code takes from where.
    widths: BTreeMap<u64, u8>,
    /// Addresses made up for functions of other modules, and where the pointers to them are.
    elsewhere: BTreeMap<u64, u64>,
    /// Places on the stack that have a name and type, and their size. What is put there is shown as
    /// an assignment, even if it could do without.
    kept: BTreeSet<(i32, i32)>,
    /// Registers and the instructions that put pointers with a type into them. A sum is not to be taken
    /// apart there, or its parts would be added to whatever is behind the pointer.
    sums: BTreeSet<(u64, u64)>,
    /// All places on the stack are like that.
    whole: bool,
    /// Types met by name, with their shape until it is filled in.
    types: HashMap<String, Option<Shape>>,
    /// Types to fill in, and how far from the first they were met.
    queue: VecDeque<(String, u32)>,
}

type Shared = Arc<Mutex<Names>>;

fn held(names: &Shared) -> MutexGuard<'_, Names> {
    names.lock().unwrap_or_else(|e| e.into_inner())
}

impl Names {
    fn new(world: Arc<World>, whole: bool) -> Self {
        Self { world, whole, asked: BTreeSet::new(), functions: BTreeSet::new(), widths: BTreeMap::new(), elsewhere: BTreeMap::new(), kept: BTreeSet::new(), sums: BTreeSet::new(), types: HashMap::new(), queue: VecDeque::new() }
    }

    fn keeps(&self) -> bool {
        self.whole || !self.kept.is_empty() || !self.sums.is_empty()
    }

    pub fn windows(&self) -> bool {
        self.world.layout.windows
    }

    pub fn lead(&self, of: &str, at: i64, any: bool) -> Option<Lead> {
        self.world.line.ask(Say::Lead(of.into(), at, any))
    }

    /// The address to tell of a function: that of the pointer to it, if it is elsewhere.
    pub fn real(&self, va: u64) -> u64 {
        self.elsewhere.get(&va).copied().unwrap_or(va)
    }

    fn address(&self, glb: &Architecture, va: u64) -> Made<Address> {
        let ram = glb.manager.get_default_code_space().ok_or(Error::Lowlevel("no memory".into()))?;
        Ok(Address::new(ram, va))
    }

    fn look(&mut self, glb: &mut Architecture, at: &[u64]) -> Made<()> {
        let new: Vec<u64> = at.iter().copied().filter(|&va| self.world.holds(va) && self.asked.insert(va)).collect();
        if new.is_empty() {
            return Ok(());
        }
        let things: Vec<Option<Thing>> = self.world.line.ask(Say::Things(new));
        for thing in things.into_iter().flatten() {
            // As above: a name that does not fit is left out.
            let _ = self.place(glb, thing);
        }
        Ok(())
    }

    fn place(&mut self, glb: &mut Architecture, thing: Thing) -> Made<()> {
        let global = glb.symboltab_ref()?.get_global_scope().ok_or(Error::Lowlevel("no scope".into()))?;
        let at = self.address(glb, thing.va)?;
        if glb.symboltab_ref()?.scope_query_container(global, &at, 1, &Address::invalid()).is_some() {
            return Ok(());
        }
        match thing.is {
            Is::Function(f) => {
                self.functions.insert(thing.va);
                self.function(glb, global, &at, &thing.name, f)
            }
            Is::Import(f) => {
                // A function that is elsewhere has no address, but needs one here. These are never in use.
                let top = glb.manager.get_default_code_space().map_or(u64::MAX, |s| s.get_highest());
                let far = top - 0xFFFF - 16 * self.elsewhere.len() as u64;
                self.elsewhere.insert(far, thing.va);
                let far = self.address(glb, far)?;
                self.function(glb, global, &far, &thing.name, f)?;
                Database::scope_add_external_ref(glb, global, &at, &far, &thing.name).map(|_| ())
            }
            Is::Data(known) => {
                let ty = known.clone().unwrap_or(Ty::Bytes(*self.widths.get(&thing.va).unwrap_or(&1)));
                let ty = self.ty(glb, &ty)?;
                if thing.volatile && let Some(ram) = at.get_space() {
                    let range = Range::new(ram.clone(), thing.va, thing.va.saturating_add(glb.types_mut()?.get(ty).get_size().max(1) as u64 - 1));
                    let manager = glb.manager.clone();
                    glb.symboltab_mut()?.set_property_range(Varnode::VOLATIL, &range, &manager);
                }
                let entry = Database::scope_add_symbol_at(glb, global, &thing.name, Some(ty), &at, &Address::invalid())?;
                lock(glb, global, entry, if known.is_some() { Varnode::NAMELOCK | Varnode::TYPELOCK } else { Varnode::NAMELOCK })
            }
        }
    }

    fn function(&mut self, glb: &mut Architecture, global: ScopeId, at: &Address, name: &str, known: Function) -> Made<()> {
        let symbol = Database::scope_add_function(glb, global, at, name)?;
        let plain = name.trim_start_matches('_');
        let own = if self.world.layout.cpu == Some(Cpu::X86) { runtime::of(plain) } else { None };
        if let Some(runtime::Helper::Math(takes)) = own {
            return self.math(glb, symbol, takes);
        }
        let id = match own {
            Some(runtime::Helper::Does(code)) => Some(injected(glb, plain, code)?),
            _ => fixup(name).and_then(|n| Some(glb.pcodeinjectlib.as_ref()?.get_payload_id(CALLFIXUP_TYPE, n))),
        }.filter(|&id| id >= 0);
        match (known.proto, known.habit) {
            _ if id.is_some() => {}
            (Some(proto), _) => self.proto(glb, symbol, &proto)?,
            (_, Some(habit)) => self.habit(glb, symbol, habit)?,
            _ => {}
        }
        if let Some(f) = Database::symbol_get_function(glb, symbol)? {
            f.get_func_proto_mut().set_no_return(known.ends);
            if let Some(id) = id {
                f.get_func_proto_mut().set_inject_id(id);
            }
        }
        Ok(())
    }

    fn pieces(&mut self, glb: &mut Architecture, proto: &Proto) -> Made<PrototypePieces> {
        let model = proto.call.and_then(|c| glb.get_model(model(c)));
        let mut pieces = PrototypePieces { model: model.or(glb.defaultfp), outtype: Some(self.ty(glb, &proto.ret)?), first_var_arg_slot: -1, ..Default::default() };
        for (name, ty) in &proto.params {
            pieces.intypes.push(self.ty(glb, ty)?);
            pieces.innames.push(name.clone());
        }
        if proto.more {
            pieces.first_var_arg_slot = pieces.intypes.len() as i32;
        }
        Ok(pieces)
    }

    /// One of the runtime that takes numbers and returns one, all in the registers for that.
    fn math(&mut self, glb: &mut Architecture, function: SymbolId, takes: usize) -> Made<()> {
        if glb.get_model(runtime::MATH).is_none() {
            let tree = xml_tree(runtime::MODEL.as_bytes())?;
            let (manager, registers) = (glb.manager.clone(), glb.translate.clone());
            let mut model = XmlDecode::with_root(Some(&manager), tree.get_root().clone(), 0);
            model.set_translate(registers.as_deref());
            glb.decode_proto(&mut model)?;
        }
        let double = self.ty(glb, &Ty::Float(8))?;
        let pieces = PrototypePieces { model: glb.get_model(runtime::MATH), outtype: Some(double), first_var_arg_slot: -1, intypes: vec![double; takes], innames: vec![String::new(); takes], ..Default::default() };
        let Some(f) = Database::symbol_get_function(glb, function)? else { return Ok(()) };
        let mut own = std::mem::take(f.get_func_proto_mut());
        let done = own.set_pieces(&pieces, glb);
        if let Some(f) = Database::symbol_get_function(glb, function)? {
            *f.get_func_proto_mut() = own;
        }
        done
    }

    /// How a function is called of which it is not known what it takes.
    fn habit(&mut self, glb: &mut Architecture, function: SymbolId, habit: Habit) -> Made<()> {
        let model = glb.get_model(model(habit.call));
        let Some(f) = Database::symbol_get_function(glb, function)? else { return Ok(()) };
        let mut own = std::mem::take(f.get_func_proto_mut());
        own.set_model(model.or(glb.defaultfp), glb);
        own.set_extra_pop(4 + habit.pops as i32);
        own.set_model_lock(true);
        if let Some(f) = Database::symbol_get_function(glb, function)? {
            *f.get_func_proto_mut() = own;
        }
        Ok(())
    }

    /// What a call through a pointer takes.
    fn call(&mut self, glb: &mut Architecture, proto: &Proto) -> Made<Box<FuncProto>> {
        let pieces = self.pieces(glb, proto)?;
        let mut own = FuncProto::default();
        own.set_internal(pieces.model.ok_or(Error::Lowlevel("no way to call".into()))?, glb.types_mut()?.get_type_void()?, glb);
        own.set_pieces(&pieces, glb)?;
        self.settle(glb, proto, &mut own);
        Ok(Box::new(own))
    }

    /// How much a function of 32-bit code takes from the stack follows from its arguments.
    fn settle(&self, glb: &Architecture, proto: &Proto, own: &mut FuncProto) {
        if proto.call.is_some_and(|c| c != Call::Cdecl) && self.world.layout.cpu == Some(Cpu::X86) {
            own.resolve_extra_pop(glb);
        }
    }

    fn proto(&mut self, glb: &mut Architecture, function: SymbolId, proto: &Proto) -> Made<()> {
        let pieces = self.pieces(glb, proto)?;
        let Some(f) = Database::symbol_get_function(glb, function)? else { return Ok(()) };
        // Taken out, as it is changed with the help of what it is a part of.
        let mut own = std::mem::take(f.get_func_proto_mut());
        let done = own.set_pieces(&pieces, glb);
        self.settle(glb, proto, &mut own);
        if let Some(f) = Database::symbol_get_function(glb, function)? {
            *f.get_func_proto_mut() = own;
        }
        done
    }

    /// Returns the size of the variable.
    fn local(&mut self, glb: &mut Architecture, scope: ScopeId, var: &Local) -> Made<i32> {
        let Some(ty) = &var.ty else { return Ok(0) };
        let ty = self.ty(glb, ty)?;
        let size = glb.types_mut()?.get(ty).get_size();
        if let Storage::Passing(hash, from) = var.storage {
            let from = self.address(glb, from)?;
            let types = glb.types.as_deref().ok_or(Error::Lowlevel("no types".into()))?;
            let symbols = glb.symboltab.as_deref_mut().ok_or(Error::Lowlevel("no names".into()))?;
            let symbol = symbols.scope_add_dynamic_symbol(scope, &var.name, Some(ty), &from, hash, types)?;
            symbols.scope_set_attribute(types, scope, symbol, Varnode::NAMELOCK | Varnode::TYPELOCK);
            return Ok(size);
        }
        let (at, from) = print::address_of(glb, &var.storage).ok_or(Error::Lowlevel("no such place".into()))?;
        let entry = Database::scope_add_symbol_at(glb, scope, &var.name, Some(ty), &at, &from)?;
        lock(glb, scope, entry, Varnode::NAMELOCK | Varnode::TYPELOCK).map(|_| size)
    }

    fn ty(&mut self, glb: &mut Architecture, ty: &Ty) -> Made<TypeId> {
        self.need(glb, ty, 0, true);
        while let Some((name, far)) = self.queue.pop_front() {
            self.define(glb, &name, far);
        }
        let xml = xml(glb, ty)?;
        read(glb, &xml)
    }

    /// Makes the names in a type known. What a pointer leads to can wait.
    fn need(&mut self, glb: &mut Architecture, ty: &Ty, far: u32, whole: bool) {
        match ty {
            Ty::Pointer(to) => self.need(glb, to, far + 1, false),
            Ty::Array(of, _) => self.need(glb, of, far, whole),
            Ty::Named(name) => {
                if !self.types.contains_key(name) && self.meet(glb, name, far).is_err() {
                    let _ = glb.types_mut().and_then(|t| t.get_type_struct(name));
                }
                if whole {
                    self.define(glb, name, far);
                } else if far <= FAR {
                    self.queue.push_back((name.clone(), far));
                }
            }
            _ => {}
        }
    }

    fn meet(&mut self, glb: &mut Architecture, name: &str, far: u32) -> Made<()> {
        self.types.insert(name.into(), None);
        let shape = match self.types.len() {
            ..=MANY => self.world.line.ask::<Option<Shape>>(Say::Shape(name.into())),
            _ => None,
        };
        let xml = match shape {
            Some(Shape::Alias(to)) => {
                self.need(glb, &to, far, true);
                format!("<def{}>{}</def>", attribute("name", name), xml(glb, &to)?)
            }
            Some(Shape::Enum { size, values }) => {
                let values = values.iter().map(|(name, value)| format!("<val{} value=\"{}\"/>", attribute("name", name), *value as i64));
                format!("<type{} size=\"{}\" metatype=\"enum_uint\">{}</type>", attribute("name", name), size.clamp(1, 8), values.collect::<String>())
            }
            Some(shape) => {
                // First by name alone, since what it holds may lead back to it.
                match shape {
                    Shape::Union { .. } => glb.types_mut()?.get_type_union(name)?,
                    _ => glb.types_mut()?.get_type_struct(name)?,
                };
                self.types.insert(name.into(), Some(shape));
                return Ok(());
            }
            None => return glb.types_mut()?.get_type_struct(name).map(|_| ()),
        };
        read(glb, &xml).map(|_| ())
    }

    /// Fills in what a struct or union holds.
    fn define(&mut self, glb: &mut Architecture, name: &str, far: u32) {
        let (what, size, fields) = match self.types.get_mut(name).and_then(|s| s.take()) {
            Some(Shape::Struct { size, fields }) => ("struct", size, fields),
            Some(Shape::Union { size, fields }) => ("union", size, fields),
            _ => return,
        };
        let mut out = format!("<type{} size=\"{size}\" metatype=\"{what}\">", attribute("name", name));
        let mut end = 0;
        for m in &fields {
            self.need(glb, &m.ty, far, true);
            let Ok(ty) = xml(glb, &m.ty) else { continue };
            let Ok(id) = read(glb, &ty) else { continue };
            let Ok(types) = glb.types_mut() else { continue };
            let width = types.get(id).get_size().max(0) as u32;
            let at = m.offset;
            // One without a size, such as `char rest[]`, only says where it starts.
            if types.get(id).is_incomplete() || width == 0 || at.saturating_add(width) > size {
                continue;
            }
            let called = attribute("name", &if m.name.is_empty() { format!("at_{at:X}") } else { m.name.clone() });
            out += &match m.bits {
                Some((first, bits)) if what == "struct" => format!("<bitfield{called} offset=\"{at}\" first=\"{first}\" size=\"{bits}\">{ty}</bitfield>"),
                _ if what == "struct" && at < end => continue,
                _ => format!("<field{called} offset=\"{at}\">{ty}</field>"),
            };
            if m.bits.is_none() {
                end = at + width;
            }
        }
        // One that cannot be stays a name.
        let _ = read(glb, &(out + "</type>"));
    }
}

/// Reads a type from what Ghidra writes one as.
fn read(glb: &mut Architecture, xml: &str) -> Made<TypeId> {
    let tree = xml_tree(xml.as_bytes())?;
    TypeFactory::decode_type(glb, &mut XmlDecode::with_root(None, tree.get_root().clone(), 0))
}

/// The number of a piece of p-code that takes the place of a call.
fn injected(glb: &mut Architecture, name: &str, code: &str) -> Made<i32> {
    let known = |glb: &Architecture| glb.pcodeinjectlib.as_ref().map_or(-1, |l| l.get_payload_id(CALLFIXUP_TYPE, name));
    if known(glb) < 0 {
        let tree = xml_tree(format!("<callfixup name=\"{name}\"><pcode><body><![CDATA[{code}]]></body></pcode></callfixup>").as_bytes())?;
        let manager = glb.manager.clone();
        decode_inject_in(glb, "hexed", "", CALLFIXUP_TYPE, &mut XmlDecode::with_root(Some(&manager), tree.get_root().clone(), 0))?;
    }
    Ok(known(glb))
}

fn attribute(name: &str, value: &str) -> String {
    let mut out = String::new();
    a_v(&mut out, name, value);
    out
}

fn xml(glb: &mut Architecture, ty: &Ty) -> Made<String> {
    let name = match ty {
        Ty::Void => return Ok("<void/>".into()),
        Ty::Pointer(to) => {
            let size = glb.manager.get_default_data_space().map_or(8, |s| s.get_addr_size());
            return Ok(format!("<type name=\"\" size=\"{size}\" metatype=\"ptr\">{}</type>", xml(glb, to)?));
        }
        Ty::Array(of, n) => {
            let of = xml(glb, of)?;
            let id = read(glb, &of)?;
            let size = glb.types_mut()?.get(id).get_align_size().checked_mul(*n as i32).filter(|&n| n > 0).ok_or(Error::Lowlevel("no size".into()))?;
            return Ok(format!("<type name=\"\" size=\"{size}\" metatype=\"array\" arraysize=\"{n}\">{of}</type>"));
        }
        Ty::Named(name) => name,
        Ty::Bytes(1) => "undefined",
        Ty::Bytes(n @ 2..=8) => &format!("undefined{n}"),
        Ty::Int(1) => "sbyte",
        Ty::Int(2) => "short",
        Ty::Int(4) => "int",
        Ty::Int(8) => "longlong",
        Ty::Uint(1) => "byte",
        Ty::Uint(2) => "ushort",
        Ty::Uint(4) => "uint",
        Ty::Uint(8) => "ulonglong",
        Ty::Bool => "bool",
        Ty::Char(1) => "char",
        Ty::Char(2) => "wchar_t",
        Ty::Char(4) => "char32_t",
        Ty::Float(4) => "float",
        Ty::Float(8) => "double",
        Ty::Float(10) => "float10",
        Ty::Code => "code",
        Ty::Bytes(n) | Ty::Int(n) | Ty::Uint(n) | Ty::Char(n) | Ty::Float(n) => return xml(glb, &Ty::Array(Box::new(Ty::Bytes(1)), *n as u32)),
    };
    Ok(format!("<typeref{}/>", attribute("name", name)))
}

/// Ghidra's name for a way to call.
fn model(call: Call) -> &'static str {
    match call {
        Call::Cdecl => "__cdecl",
        Call::Stdcall => "__stdcall",
        Call::Thiscall => "__thiscall",
        Call::Fastcall => "__fastcall",
    }
}

/// The name of what Ghidra puts in the place of a call to a helper of the compiler, if it does.
fn fixup(name: &str) -> Option<&'static str> {
    Some(match name.trim_start_matches('_') {
        "chkstk" | "chkstk_ms" | "alloca_probe" | "alloca_probe_8" | "alloca_probe_16" => "alloca_probe",
        "guard_dispatch_icall" | "guard_dispatch_icall_nop" => "guard_dispatch_icall",
        "security_check_cookie" => "security_check_cookie",
        "RTC_CheckEsp" => "__RTC_CheckEsp",
        "SEH_prolog" => "SEH_prolog",
        "SEH_prolog4" | "SEH_prolog4_GS" => "SEH_prolog4",
        "EH_prolog" => "EH_prolog",
        "EH_prolog3" | "EH_prolog3_GS" | "EH_prolog3_catch" | "EH_prolog3_catch_GS" => "EH_prolog3",
        "SEH_epilog" | "SEH_epilog4" | "SEH_epilog4_GS" | "EH_epilog3" | "EH_epilog3_GS" | "EH_epilog3_catch" | "EH_epilog3_catch_GS" => "EH_epilog3",
        _ => return None,
    })
}

fn lock(glb: &mut Architecture, scope: ScopeId, entry: EntryId, what: u32) -> Made<()> {
    let types = glb.types.as_deref().ok_or(Error::Lowlevel("no types".into()))?;
    let symbols = glb.symboltab.as_deref_mut().ok_or(Error::Lowlevel("no names".into()))?;
    let symbol = symbols.entry(entry).get_symbol();
    symbols.scope_set_attribute(types, scope, symbol, what);
    Ok(())
}

/// Notes which bits an operation needs of what it reads. Where Ghidra finds two values to be the same it
/// leaves one of them, with the bits that were needed of that one, and takes a value of which nothing is
/// needed for 0. So the bits that the readers of the other one need have to be added.
fn reads(op: OpId, f: &mut Funcdata, glb: &mut Architecture) {
    let mut list = vec![];
    let o = f.op(op);
    if o.is_call() {
        if let Some(call) = f.get_call_specs_op(op) {
            ActionDeadCode::mark_consumed_parameters(call, f, glb, &mut list);
        }
    } else if o.code() == OpCode::Return {
        let bits = ActionDeadCode::gather_consumed_return(f, glb);
        for i in 1..f.op(op).num_input() {
            ActionDeadCode::push_consumed(f, bits, f.op(op).get_in(i), &mut list);
        }
    } else if let Some(out) = o.get_out() {
        list.push(out);
    } else if o.code() != OpCode::Branchind {
        for i in 0..f.op(op).num_input() {
            ActionDeadCode::push_consumed(f, !0, f.op(op).get_in(i), &mut list);
        }
    }
    while !list.is_empty() {
        ActionDeadCode::propagate_consumed(f, glb, &mut list);
    }
}

/// Asks for the names of addresses that only become known as the code is worked out, such as those
/// that ARM makes from two parts. And makes a cast, which nothing sees through, of what is put into
/// variables that have a name: so they stay, until `work` makes copies of the casts again.
struct Look {
    base: RuleBase,
    names: Shared,
    /// Ghidra's rule for all other copies. It would be first, so it is switched off and called here.
    copies: RulePropagateCopy,
}

impl Look {
    fn new(group: &str, names: &Shared) -> Self {
        Self { base: RuleBase::new(group, 0, "look"), names: names.clone(), copies: RulePropagateCopy::new(group) }
    }
}

impl Rule for Look {
    fn base(&self) -> &RuleBase {
        &self.base
    }

    fn base_mut(&mut self) -> &mut RuleBase {
        &mut self.base
    }

    fn clone_rule(&self, groups: &ActionGroupList) -> Option<Box<dyn Rule>> {
        let group = &self.base.basegroup;
        groups.contains(group).then(|| Box::new(Look::new(group, &self.names)) as Box<dyn Rule>)
    }

    fn get_op_list(&self, ops: &mut Vec<OpCode>) {
        ops.extend((1..OpCode::Max as i64).filter_map(OpCode::from_index));
    }

    fn apply_op(&mut self, op: OpId, f: &mut Funcdata, glb: &mut Architecture) -> Made<i32> {
        reads(op, f, glb);
        let o = f.op(op);
        // The program writes there, whoever reads it. Seen before anything can be found to be without use.
        if let Some(out) = o.get_out().filter(|_| f.get_heritage_pass() <= 1).filter(|&v| f.vn(v).get_space().is_some_and(|s| s.get_name() == "ram")) {
            f.vbank.get_mut(out).set_addr_force(&mut f.highs);
        }
        let o = f.op(op);
        if !matches!(o.code(), OpCode::Copy | OpCode::Load | OpCode::Store | OpCode::Call | OpCode::Callind | OpCode::IntAdd | OpCode::Return) {
            return Ok(0);
        }
        let places: Vec<u64> = (0..o.num_input()).filter_map(|i| place(f, o.get_in(i))).collect();
        let to = o.get_out().filter(|_| o.code() == OpCode::Copy && !f.is_jumptable_recovery_on()).map(|v| f.vn(v));
        let mut names = held(&self.names);
        names.look(glb, &places)?;
        if o.code() == OpCode::IntAdd && !names.sums.is_empty() && let Some(out) = o.get_out() {
            let (v, at) = (f.vn(out), o.get_addr().clone());
            if v.get_space().is_some_and(|s| s.get_name() == "register") && names.sums.contains(&(v.get_offset(), at.get_offset())) {
                let (size, cast) = (v.get_size(), f.new_op(1, &at));
                f.op_unset_output(op)?;
                let sum = f.new_unique_out(size, op, glb)?;
                f.op_set_opcode(cast, OpCode::Cast, glb);
                f.op_set_output(cast, out, glb)?;
                f.op_set_input(cast, sum, 0)?;
                f.op_insert_after(cast, op);
                return Ok(1);
            }
        }
        let Some(to) = to.filter(|_| names.keeps()) else { return Ok(0) };
        let on_stack = to.get_space().is_some_and(|s| s.get_type() == SpaceType::Spacebase);
        if on_stack && print::offset(to.get_addr()).is_some_and(|at| at < 0 && names.whole || names.kept.contains(&(at, to.get_size()))) {
            f.op_set_opcode(op, OpCode::Cast, glb);
            return Ok(1);
        }
        drop(names);
        self.copies.apply_op(op, f, glb)
    }
}
