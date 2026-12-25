//! The finished function as text, with what every token means.
use super::{engine::Names, *};
use ghidra_decompiler::{
    address::Address,
    architecture::Architecture,
    database::{Database, EntryId, ScopeId, Symbol, SymbolId},
    error::Result as Made,
    funcdata::Funcdata,
    opcodes::OpCode,
    prettyprint::*,
    space::{SpaceRef, SpaceType},
    types::{TypeFactory, TypeId, TypeMetatype},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

/// A token as it is printed. What it means can only be looked up when printing is over.
struct Token {
    range: Range<u32>,
    kind: Kind,
    op: Option<OpMark>,
    what: What,
}

enum What {
    Nothing,
    Value(VarnodeMark),
    Declared(SymbolId),
    /// Named in full or for its address, by the operation that makes the address.
    Pointed,
    Called,
    Known(Means),
}

/// Takes what `EmitPrettyPrint` has broken into lines.
struct Tokens {
    base: EmitBase,
    text: Vec<u8>,
    list: Arc<Mutex<Vec<Token>>>,
    declared: Option<SymbolId>,
}

impl Tokens {
    fn put(&mut self, text: &str, kind: Kind, op: Option<OpMark>, what: What) -> Made<()> {
        let start = self.text.len() as u32;
        self.text.extend(text.as_bytes());
        if !text.trim().is_empty() {
            self.list.lock().unwrap_or_else(|e| e.into_inner()).push(Token { range: start..self.text.len() as u32, kind, op, what });
        }
        Ok(())
    }
}

fn kind(color: SyntaxHighlight, plain: Kind) -> Kind {
    match color {
        SyntaxHighlight::KeywordColor => Kind::Keyword,
        SyntaxHighlight::CommentColor => Kind::Comment,
        SyntaxHighlight::TypeColor => Kind::Type,
        SyntaxHighlight::FuncnameColor => Kind::Function,
        SyntaxHighlight::VarColor => Kind::Variable,
        SyntaxHighlight::ConstColor => Kind::Constant,
        SyntaxHighlight::ParamColor => Kind::Parameter,
        SyntaxHighlight::GlobalColor => Kind::Global,
        _ => plain,
    }
}

impl Emit for Tokens {
    fn base(&self) -> &EmitBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut EmitBase {
        &mut self.base
    }
    fn as_dyn(&mut self) -> &mut dyn Emit {
        self
    }
    fn begin_document(&mut self) -> Made<i32> {
        Ok(0)
    }
    fn end_document(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn begin_function(&mut self, _: Option<&FuncMark>) -> Made<i32> {
        Ok(0)
    }
    fn end_function(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn begin_block(&mut self, _: Option<BlockMark>) -> Made<i32> {
        Ok(0)
    }
    fn end_block(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn tag_line(&mut self) -> Made<()> {
        self.tag_line_indent(self.base.indentlevel)
    }
    fn tag_line_indent(&mut self, indent: i32) -> Made<()> {
        self.text.push(b'\n');
        self.text.resize(self.text.len() + indent.max(0) as usize, b' ');
        Ok(())
    }
    fn begin_return_type(&mut self, _: Option<VarnodeMark>) -> Made<i32> {
        Ok(0)
    }
    fn end_return_type(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn begin_var_decl(&mut self, symbol: Option<SymbolMark>) -> Made<i32> {
        self.declared = symbol.map(|s| s.id);
        Ok(0)
    }
    fn end_var_decl(&mut self, _: i32) -> Made<()> {
        self.declared = None;
        Ok(())
    }
    fn begin_statement(&mut self, _: Option<OpMark>) -> Made<i32> {
        Ok(0)
    }
    fn end_statement(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn begin_func_proto(&mut self) -> Made<i32> {
        Ok(0)
    }
    fn end_func_proto(&mut self, _: i32) -> Made<()> {
        Ok(())
    }
    fn tag_variable(&mut self, name: &str, color: SyntaxHighlight, value: Option<VarnodeMark>, op: Option<OpMark>) -> Made<()> {
        let what = value.map(What::Value).or(self.declared.map(What::Declared)).unwrap_or(What::Pointed);
        self.put(name, kind(color, Kind::Variable), op, what)
    }
    fn tag_op(&mut self, name: &str, color: SyntaxHighlight, op: Option<OpMark>) -> Made<()> {
        self.put(name, kind(color, Kind::Sign), op, What::Nothing)
    }
    fn tag_func_name(&mut self, name: &str, color: SyntaxHighlight, function: Option<&FuncMark>, op: Option<OpMark>) -> Made<()> {
        let what = function.map_or(What::Called, |f| What::Known(Means::Function(f.entry.get_offset())));
        self.put(name, kind(color, Kind::Function), op, what)
    }
    fn tag_type(&mut self, name: &str, color: SyntaxHighlight, ty: Option<&TypeMark>) -> Made<()> {
        let name_of = ty.map_or(name, |t| &t.name);
        self.put(name, kind(color, Kind::Type), None, What::Known(Means::Type(if name_of.is_empty() { name } else { name_of }.into())))
    }
    fn tag_field(&mut self, name: &str, _: SyntaxHighlight, of: Option<&TypeMark>, offset: i32, op: Option<OpMark>) -> Made<()> {
        let what = of.map_or(What::Nothing, |t| What::Known(Means::Field(t.name.clone(), offset as u32)));
        self.put(name, Kind::Field, op, what)
    }
    fn tag_bit_field(&mut self, name: &str, _: SyntaxHighlight, _: Option<&TypeMark>, _: i32, op: Option<OpMark>) -> Made<()> {
        self.put(name, Kind::Field, op, What::Nothing)
    }
    fn tag_comment(&mut self, text: &str, _: SyntaxHighlight, _: Option<&SpaceRef>, _: u64) -> Made<()> {
        self.put(text, Kind::Comment, None, What::Nothing)
    }
    fn tag_label(&mut self, name: &str, _: SyntaxHighlight, _: Option<&SpaceRef>, at: u64) -> Made<()> {
        self.put(name, Kind::Label, None, What::Known(Means::Label(at)))
    }
    fn tag_case_label(&mut self, name: &str, color: SyntaxHighlight, op: Option<OpMark>, value: u64) -> Made<()> {
        let kind = kind(color, Kind::Constant);
        self.put(name, kind, op, if kind == Kind::Constant { What::Known(Means::Constant(value)) } else { What::Nothing })
    }
    fn print(&mut self, text: &str, color: SyntaxHighlight) -> Made<()> {
        self.put(text, kind(color, Kind::Sign), None, What::Nothing)
    }
    fn open_paren(&mut self, paren: &str, _: i32) -> Made<i32> {
        self.base.parenlevel += 1;
        self.put(paren, Kind::Sign, None, What::Nothing)?;
        Ok(0)
    }
    fn close_paren(&mut self, paren: &str, _: i32) -> Made<()> {
        self.base.parenlevel -= 1;
        self.put(paren, Kind::Sign, None, What::Nothing)
    }
    fn set_output_stream(&mut self, text: Vec<u8>) {
        self.text = text;
    }
    fn get_output_stream(&mut self) -> &mut Vec<u8> {
        &mut self.text
    }
    fn emits_markup(&self) -> bool {
        false
    }
}

pub fn print(f: &mut Funcdata, glb: &mut Architecture, names: &Names, columns: u32) -> Made<Pseudo> {
    let list = Arc::new(Mutex::new(vec![]));
    let tokens = Tokens { base: EmitBase::new(), text: vec![], list: list.clone(), declared: None };
    let ((), text) = glb.with_printer(Some(f), |printer, context| {
        let mut emit = EmitPrettyPrint::new();
        emit.lowlevel = Box::new(tokens);
        emit.set_indent_increment(4);
        emit.set_max_line_size(columns as i32)?;
        printer.base_mut().emit = Box::new(emit);
        printer.doc_function(context)
    })?;
    let tokens = std::mem::take(&mut *list.lock().unwrap_or_else(|e| e.into_inner()));
    let mut out = Pseudo::default();
    let mut seen = HashMap::new();
    // It begins and ends with an empty line.
    let blank = text.len() - text.trim_start_matches('\n').len();
    for t in tokens {
        let at = t.op.map(|o| f.op(o.id).get_addr().get_offset());
        let word = &text[t.range.start as usize..t.range.end as usize];
        let (mut kind, mut means) = (t.kind, Means::Nothing);
        match t.what {
            What::Nothing => {}
            What::Known(m) => means = m,
            What::Called => {
                let to = t.op.and_then(|o| f.get_call_specs_op(o.id)).map(|c| f.call_spec(c).get_entry_address().clone());
                means = to.filter(|a| !a.is_invalid()).map_or(Means::Nothing, |a| Means::Function(names.real(a.get_offset())));
            }
            What::Value(v) => {
                let value = f.vn(v.id);
                let (constant, offset) = (value.is_constant(), value.get_offset());
                let symbol = value.get_high_option().and_then(|h| f.high_get_symbol(h, glb));
                if constant && matches!(kind, Kind::Constant | Kind::Global) {
                    // Text is printed in the place of its address.
                    let is_text = word.starts_with(['"', 'L', 'u', 'U']);
                    means = if is_text || kind == Kind::Global { Means::Global(offset) } else { Means::Constant(offset) };
                } else if let Some(s) = symbol {
                    (kind, means) = variable(glb, s, word, &mut out, &mut seen, kind)?;
                }
            }
            What::Pointed => {
                let to = t.op.map(|o| f.op(o.id)).filter(|o| o.code() == OpCode::Ptrsub).and_then(|o| f.vn(o.get_in(1)).get_high_option());
                if let Some(s) = to.and_then(|h| f.high_get_symbol(h, glb)) {
                    (kind, means) = variable(glb, s, word, &mut out, &mut seen, kind)?;
                }
            }
            What::Declared(s) => (kind, means) = variable(glb, s, word, &mut out, &mut seen, kind)?,
        }
        out.marks.push(Mark { range: t.range.start - blank as u32..t.range.end - blank as u32, kind, at, means });
    }
    out.text = text.trim_matches('\n').to_string() + "\n";
    Ok(out)
}

fn variable(glb: &Architecture, symbol: SymbolId, word: &str, out: &mut Pseudo, seen: &mut HashMap<SymbolId, u32>, kind: Kind) -> Made<(Kind, Means)> {
    let symbols = glb.symboltab_ref()?;
    let s = symbols.symbol(symbol);
    if symbols.scope(s.get_scope()).is_global() {
        let at = (s.num_entries() > 0).then(|| symbols.entry(s.get_map_entry_index(0)).get_addr().get_offset());
        return Ok((Kind::Global, at.map_or(Means::Nothing, Means::Global)));
    }
    let n = *seen.entry(symbol).or_insert_with(|| {
        let ty = s.get_type().and_then(|t| Some(c(glb.types.as_deref()?, t))).unwrap_or_default();
        let storage = if s.num_entries() == 1 { storage(glb, s, s.get_map_entry_index(0)) } else { None };
        out.variables.push(Variable { name: word.into(), ty, storage, guess: !s.is_name_locked() });
        out.variables.len() as u32 - 1
    });
    Ok((if s.get_category() == Symbol::FUNCTION_PARAMETER { Kind::Parameter } else { kind }, Means::Variable(n)))
}

/// A type as C writes it.
fn c(types: &TypeFactory, ty: TypeId) -> String {
    let t = types.get(ty);
    match t.get_metatype() {
        _ if !t.get_display_name().is_empty() => t.get_display_name().into(),
        TypeMetatype::Ptr => {
            let to = c(types, t.get_ptr_to());
            format!("{to}{}*", if to.ends_with('*') { "" } else { " " })
        }
        TypeMetatype::Array => {
            let of = types.get(t.get_base());
            format!("{}[{}]", c(types, t.get_base()), t.get_size() / of.get_align_size().max(1))
        }
        TypeMetatype::Code => "code".into(),
        _ => format!("undefined{}", t.get_size()),
    }
}

/// The same for telling it to another round.
pub fn back(types: &TypeFactory, ty: TypeId) -> Ty {
    let t = types.get(ty);
    let size = t.get_size().clamp(0, 255) as u8;
    match t.get_metatype() {
        TypeMetatype::Void => Ty::Void,
        TypeMetatype::Ptr => back(types, t.get_ptr_to()).to(),
        TypeMetatype::Code => Ty::Code,
        TypeMetatype::Bool => Ty::Bool,
        TypeMetatype::Float => Ty::Float(size),
        TypeMetatype::Int | TypeMetatype::Uint if t.is_char_print() => Ty::Char(size),
        TypeMetatype::Int => Ty::Int(size),
        TypeMetatype::Uint => Ty::Uint(size),
        TypeMetatype::Struct | TypeMetatype::Union | TypeMetatype::EnumInt | TypeMetatype::EnumUint => Ty::Named(t.get_name().into()),
        _ => Ty::Bytes(size),
    }
}

/// A variable of a function, before there is a text.
#[derive(PartialEq)]
pub struct Held {
    pub symbol: SymbolId,
    pub storage: Option<Storage>,
    pub param: Option<usize>,
    /// Its type is not to be found out.
    pub locked: bool,
}

pub fn held(glb: &Architecture, symbol: SymbolId) -> Made<Option<Held>> {
    let symbols = glb.symboltab_ref()?;
    let s = symbols.symbol(symbol);
    if symbols.scope(s.get_scope()).is_global() {
        return Ok(None);
    }
    let storage = if s.num_entries() == 1 { storage(glb, s, s.get_map_entry_index(0)) } else { None };
    let param = (s.get_category() == Symbol::FUNCTION_PARAMETER).then(|| s.get_category_index() as usize);
    Ok(Some(Held { symbol, storage, param, locked: s.is_type_locked() }))
}

pub fn register(glb: &Architecture, at: &Address, size: i32) -> Option<String> {
    let space = at.get_space().filter(|s| s.get_name() == "register")?;
    Some(glb.translate.as_ref()?.get_register_name(space, at.get_offset(), size))
}

fn storage(glb: &Architecture, symbol: &Symbol, entry: EntryId) -> Option<Storage> {
    let e = glb.symboltab_ref().ok()?.entry(entry);
    let from = e.get_first_use_address();
    let from = if from.is_invalid() || symbol.get_category() == Symbol::FUNCTION_PARAMETER { 0 } else { from.get_offset() };
    if e.is_dynamic() {
        return Some(Storage::Passing(e.get_hash(), from));
    }
    let (at, space) = (e.get_addr(), e.get_addr().get_space()?);
    // A step within an instruction has no place. The instruction tells them apart well enough.
    if space.get_type() == SpaceType::Internal && from != 0 {
        return Some(Storage::Passing(0, from));
    }
    match space.get_type() {
        SpaceType::Spacebase => offset(at).map(Storage::Stack),
        SpaceType::Processor if space.get_name() == "register" => {
            let name = glb.translate.as_ref()?.get_register_name(space, at.get_offset(), e.get_size());
            (!name.is_empty()).then_some(Storage::Register(name, from))
        }
        SpaceType::Processor => Some(Storage::Memory(at.get_offset())),
        _ => None,
    }
}

/// How far a place on the stack is from the return address.
pub fn offset(at: &Address) -> Option<i32> {
    let unused = 64 - 8 * at.get_space()?.get_addr_size().min(8);
    Some(((at.get_offset() << unused) as i64 >> unused) as i32)
}

/// Removes variables that were told of but are not in the text.
pub fn leave_out(f: &mut Funcdata, glb: &mut Architecture, scope: ScopeId) -> Made<()> {
    let used: HashSet<_> = f.highs.ids().into_iter().filter_map(|h| f.high_get_symbol(h, glb)).collect();
    let symbols = glb.symboltab_mut()?;
    for e in entries(symbols, scope) {
        let symbol = symbols.entry(e).get_symbol();
        if symbols.symbol(symbol).is_name_locked() && symbols.symbol(symbol).get_category() < 0 && !used.contains(&symbol) {
            symbols.scope_remove_symbol(scope, symbol);
        }
    }
    Ok(())
}

fn entries(symbols: &Database, scope: ScopeId) -> Vec<EntryId> {
    let own = symbols.scope(scope);
    let (mut next, end) = (symbols.scope_begin(scope), symbols.scope_end(scope));
    let mut entries = symbols.scope_dynamic_entries(scope).to_vec();
    while !next.equals(&end, own) {
        entries.push(next.get(own));
        next.advance(own);
    }
    entries
}

/// Where a storage is, and the instruction from which on.
pub fn address_of(glb: &Architecture, storage: &Storage) -> Option<(Address, Address)> {
    match storage {
        Storage::Stack(offset) => Some((Address::new(glb.manager.get_stack_space()?, *offset as i64 as u64 & glb.manager.get_stack_space()?.get_highest()), Address::invalid())),
        Storage::Register(name, from) if *from != 0 => {
            let r = glb.translate.as_ref()?.get_register(name).ok()?;
            Some((Address::new(r.space?, r.offset), Address::new(glb.manager.get_default_code_space()?, *from)))
        }
        _ => None,
    }
}

/// The variable kept there, as `storage` tells it. A parameter may take less than the register named.
pub fn kept_in(glb: &Architecture, scope: ScopeId, at: &Storage) -> Option<SymbolId> {
    let symbols: &Database = glb.symboltab_ref().ok()?;
    let place = |at: &Storage| match at {
        Storage::Register(r, 0) => glb.translate.as_ref()?.get_register(r).ok().map(|r| r.offset),
        _ => None,
    };
    let own = place(at);
    entries(symbols, scope).into_iter().find_map(|e| {
        let symbol = symbols.entry(e).get_symbol();
        storage(glb, symbols.symbol(symbol), e).is_some_and(|s| s == *at || own.is_some() && place(&s) == own).then_some(symbol)
    })
}
