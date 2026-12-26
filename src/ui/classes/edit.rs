//! The fields that open in a row: for names, values, types and comments.
//!
//! `open` makes one and `cell` draws it. What was typed is only taken at Enter and Tab, and by `tend` in the
//! next frame, when the app can be changed. If it cannot be that, the field stays and says why.
use super::{
    commit,
    keys::{self, Do, Rows},
    menu,
    model::{Act, Cell, Key, Pane, Part, Pinned},
    rows::{self, Row, Shown},
    subject,
};
use crate::{
    dbg::moment::When,
    re::{
        source::amend::{Expect, Op, Over},
        types::{Kind, Type, Types, parse, read},
    },
    ui::{
        app::App,
        doc::Action,
        panels::types,
        panes::zoom,
        theme::{self, *},
        widgets::{accent_outline, hline, plural, submitted, text_at, text_right},
    },
};
use eframe::egui::{
    self, Align, Align2, Context, CursorIcon, EventFilter, Id, Key as Press, Layout, Modifiers, Popup, PopupCloseBehavior, PopupKind, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo, accesskit::Role, pos2, text::{CCursor, CCursorRange}, vec2,
};

/// Types that are offered at once.
const OFFERS: usize = 8;
/// The way Tab goes through a row.
const ORDER: [Part; 4] = [Part::Name, Part::Value, Part::Type, Part::Comment];
/// Frames that a field can be out of sight before it is closed.
const GONE: u64 = 3;
/// The least room for a field.
const NARROW: f32 = 84.0;

/// What is being typed, and where.
#[derive(Clone, PartialEq, Debug)]
pub struct Editing {
    pub cell: Cell,
    pub text: String,
    /// What a value is written to, fixed when the field was opened.
    pub pinned: Option<Pinned>,
}

/// What the open field is drawn with. It is nobody else's business.
#[derive(Clone, Default)]
struct Field {
    cell: Option<Cell>,
    /// The text it was opened with. As long as that is still there, nobody has said anything.
    from: Option<String>,
    /// The document and the object that it was opened in.
    place: Option<(u64, Option<(usize, String)>)>,
    /// Only the number of an array is selected, since that is what was asked for.
    count: bool,
    /// What was typed, and why it cannot be that.
    wrong: Option<(String, String)>,
    /// Types with their sizes, for what was typed then.
    offers: (String, Vec<(String, u64)>),
    pick: Option<usize>,
    /// The frame it was drawn in.
    drawn: u64,
}

/// What was typed, until the app can be changed.
#[derive(Clone)]
struct Typed {
    row: Row,
    cell: Cell,
    text: String,
    /// It is what was there when the field was opened.
    same: bool,
    bytes: Vec<u8>,
    /// Tab goes on to the cell beside it, forward or back.
    on: Option<bool>,
}

fn field_id() -> Id {
    Id::unique("classes-cell")
}

fn typed_id() -> Id {
    Id::unique("classes-cell-typed")
}

/// Where Tab goes next: from which cell, and forward or back.
fn beside_id() -> Id {
    Id::unique("classes-cell-beside")
}

fn asked_id() -> Id {
    Id::unique("classes-asked")
}

/// Do something as soon as the app is not lent out. The menus have no other way.
pub(super) fn ask(ctx: &Context, what: Do) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Do>>(asked_id()).push(what));
    ctx.request_repaint();
}

// ---------------------------------------------------------------- Opening

/// Open the field of a cell, or say why there is none.
pub(super) fn open(app: &mut App, ctx: &Context, row: &Row, part: Part) -> Result<(), String> {
    let site = keys::site(app).ok_or("Open a file or start a program first")?;
    let mut pinned = None;
    let function = row.locked == Some(rows::CALL) && part == Part::Name;
    if !function && matches!(part, Part::Name | Part::Type | Part::Comment | Part::Size) {
        // Where nothing can be changed there is nothing to type.
        keys::change(&app.classes.pane, site.object.as_ref().map(|o| &*o.at), std::slice::from_ref(row), vec![], "")?;
    }
    let text = match part {
        Part::Name if function => keys::function(app, &site, row)?.1,
        Part::Name => name(row).to_string(),
        Part::Comment => row.comment.to_string(),
        Part::Type => written(row),
        Part::Address => String::new(),
        Part::Size if row.class.is_empty() => return Err("There is no class yet. Name or type a field and one is made".into()),
        Part::Size => "8".into(),
        Part::Value => {
            let p = pin(app, &site, row)?;
            let y = commit::read(app, site.doc).ok_or("The file was closed")?;
            let text = if unknown(row) { Some(bytes(&p.was)) } else { types::spelled_bytes(y.types(), &(p.ty.clone(), p.bits), &p.was) };
            pinned = Some(p);
            text.ok_or("Change its fields one by one")?
        }
    };
    begin(app, ctx, Editing { cell: Cell { key: row.key.clone(), what: part }, text, pinned }, false);
    Ok(())
}

/// Open the name or the size of the class that is shown. Their cell has no row.
pub(super) fn head(app: &mut App, ctx: &Context, part: Part) -> Result<(), String> {
    let class = keys::open_class(app)?;
    let c = keys::site(app).and_then(|s| commit::read(app, s.doc)).ok_or("The file was closed")?.class(&class).map_err(|_| "Copy it to your types first")?;
    if let Some(why) = c.locked {
        return Err(why.into());
    }
    let text = if part == Part::Size { format!("0x{:X}", c.size) } else { c.name.clone() };
    begin(app, ctx, Editing { cell: Cell { key: Key::default(), what: part }, text, pinned: None }, false);
    Ok(())
}

/// Say how many of them there are, beginning with as many as are chosen.
pub(super) fn array(app: &mut App, ctx: &Context, rows: &dyn Rows, row: &Row) -> Result<(), String> {
    let all = keys::chosen(&app.classes.pane, rows, row);
    let first = all.first().unwrap_or(row).clone();
    let total: u32 = all.iter().map(|r| r.at.len).sum();
    open(app, ctx, &first, Part::Type)?;
    let text = match &first.ty {
        _ if unknown(&first) && total.is_multiple_of(4) => format!("int[{}]", total / 4),
        _ if unknown(&first) => format!("BYTE[{total}]"),
        // One that is an array already gets another number.
        Type::Array(t, n) if all.len() == 1 => format!("{}[{n}]", read::name(t)),
        ty => format!("{}[{}]", read::name(ty), (total / first.at.len.max(1)).max(2)),
    };
    begin(app, ctx, Editing { cell: Cell { key: first.key, what: Part::Type }, text, pinned: None }, true);
    Ok(())
}

/// Open the next cell of a row that can be typed into, from this one on, or the one before.
pub(super) fn beside(app: &mut App, ctx: &Context, row: &Row, from: Option<Part>, on: bool) -> Result<(), String> {
    let mut order = ORDER.to_vec();
    if !on {
        order.reverse();
    }
    let after = from.and_then(|p| order.iter().position(|o| *o == p)).map_or(0, |i| i + 1);
    let mut why = String::new();
    for part in &order[after..] {
        match open(app, ctx, row, *part) {
            Ok(()) => return Ok(()),
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn begin(app: &mut App, ctx: &Context, e: Editing, count: bool) {
    app.classes.pane.choice = None;
    let f = Field { from: Some(e.text.clone()), place: place(app), count, drawn: ctx.cumulative_pass_nr(), ..Default::default() };
    app.classes.pane.editing = Some(e);
    ctx.data_mut(|d| d.insert_temp(field_id(), f));
    ctx.request_repaint();
}

/// What the rows are of now.
fn place(app: &App) -> Option<(u64, Option<(usize, String)>)> {
    let doc = subject(app)?;
    Some((doc, commit::nth(app, doc).zip(commit::shown(app, doc).map(|o| o.at))))
}

fn unknown(row: &Row) -> bool {
    matches!(row.what, Shown::Unknown | Shown::Gap)
}

fn name(row: &Row) -> &str {
    if unknown(row) { "" } else { &row.name }
}

fn written(row: &Row) -> String {
    if unknown(row) { String::new() } else { read::name(&row.ty) }
}

fn bytes(all: &[u8]) -> String {
    all.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// Everything a value of a row depends on, as it is now.
fn pin(app: &App, site: &keys::Site, row: &Row) -> Result<Pinned, String> {
    match row.what {
        Shown::Gap => return Err("There is nothing in the padding".into()),
        Shown::Group | Shown::Base => return Err("Change its fields one by one".into()),
        Shown::Table => return Err("The table belongs to its virtual functions".into()),
        Shown::Again => return Err("It is open above already".into()),
        Shown::More(_) | Shown::Full => return Err("There is nothing to change here".into()),
        _ => {}
    }
    let d = app.docs.iter().find(|d| d.id == site.doc).ok_or("The file was closed")?;
    let mut pid = None;
    if d.live.is_some() {
        pid = Some(app.debug.view().filter(|v| v.alive()).ok_or("The program has ended")?.pid);
        if app.debug.past.when != When::Now {
            return Err("Go back to now first".into());
        }
    }
    let va = row.va.ok_or("There is nothing there")?;
    let object = site.object.as_ref().ok_or("Type an address first")?;
    let n = if unknown(row) { row.at.len as u64 } else { commit::read(app, site.doc).map_or(0, |y| y.types().size_of(&row.ty)) };
    if n == 0 || n > 1 << 16 {
        return Err("Change its fields one by one".into());
    }
    let was = site.read(app, va, n as usize).ok_or_else(|| format!("The memory at {va:X} cannot be read"))?;
    Ok(Pinned { doc: site.doc, pid, at: object.at.clone(), path: row.key.clone(), class: object.ty.clone(), va, ty: row.ty.clone(), bits: row.bits, was, is: vec![] })
}

// ---------------------------------------------------------------- Drawing

/// Bytes for the value that was typed.
fn value(types: &Types, row: &Row, e: &Editing) -> Result<Vec<u8>, String> {
    if !unknown(row) {
        return types::encode(types, &(row.ty.clone(), row.bits), &e.text, true, false);
    }
    let n = row.at.len as usize;
    let digits: String = e.text.split_whitespace().collect();
    let all: Option<Vec<u8>> = (digits.is_ascii() && digits.len() == 2 * n).then(|| (0..n).map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()).collect()).flatten();
    all.ok_or_else(|| format!("Type {} in hex, such as {}", plural(n as u64, "byte", "bytes"), bytes(&(1..=n.min(4) as u8).collect::<Vec<_>>())))
}

/// How many bytes. Only with `0x` is it hex.
fn size(text: &str) -> Result<u32, String> {
    let t = text.trim();
    let n = t.strip_prefix("0x").or(t.strip_prefix("0X")).map_or_else(|| t.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
    n.filter(|n| *n > 0).ok_or_else(|| "Type how many bytes, such as 8 or 0x40".into())
}

/// The same number of bytes in hex, or in decimal if it was typed in hex. Nothing where that is the same digit.
pub(super) fn other_form(text: &str) -> Option<String> {
    let n = size(text).ok().filter(|n| *n > 9)?;
    Some(if text.contains(['x', 'X']) { format!("= {n}") } else { format!("= 0x{n:X}") })
}

/// An offset, as the rows show it.
fn offset(text: &str) -> Result<u32, String> {
    let t = text.trim().trim_start_matches('+');
    u32::from_str_radix(t.strip_prefix("0x").or(t.strip_prefix("0X")).unwrap_or(t), 16).map_err(|_| "Type an offset in hex, such as 18".into())
}

/// Draws the open field of this cell. Returns whether it is still open.
pub fn cell(ui: &mut Ui, rect: Rect, row: &Row, s: &mut Pane, types: &Types, actions: &mut Vec<Action>) -> bool {
    let Some(mut e) = s.editing.take() else { return false };
    let (ctx, id, part) = (ui.ctx().clone(), field_id(), e.cell.what);
    let mut f: Field = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if f.cell.as_ref() != Some(&e.cell) {
        select(&ctx, id, &e.text, f.count);
        f.cell = Some(e.cell.clone());
        if part == Part::Type {
            // Nothing was typed yet, so these are the ones that are wanted most.
            let own = s.yours.as_ref().map(|y| y.1.names().take(OFFERS / 2).map(String::from).collect::<Vec<_>>()).unwrap_or_default();
            let mut all = common(types, own.iter().map(|n| &**n));
            all.truncate(OFFERS);
            f.offers = (e.text.clone(), all);
        }
    }
    // Beside the address there may be next to no room. A number of bytes needs little, and more would cover its label.
    let rect = if rect.width() < NARROW && part != Part::Size { rect.with_min_x(rect.right() - NARROW) } else { rect };
    f.drawn = ctx.cumulative_pass_nr();

    // ---- Keys that a field would not leave to us ----
    let mut on = None;
    let mut escape = false;
    if ui.memory(|m| m.has_focus(id)) {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::SHIFT, Press::Tab) {
                on = Some(false);
            } else if i.consume_key(Modifiers::NONE, Press::Tab) {
                on = Some(true);
            }
            escape = i.consume_key(Modifiers::NONE, Press::Escape);
            let n = f.offers.1.len();
            if part == Part::Type && n > 0 {
                if i.consume_key(Modifiers::NONE, Press::ArrowDown) {
                    f.pick = Some(picked(&f, &e.text, types).map_or(0, |p| (p + 1) % n));
                } else if i.consume_key(Modifiers::NONE, Press::ArrowUp) {
                    f.pick = Some(picked(&f, &e.text, types).map_or(n - 1, |p| (p + n - 1) % n));
                }
            }
        });
    }

    // ---- The field ----
    let wrong = |e: &Editing, f: &Field| -> Option<String> {
        if let Some((text, why)) = &f.wrong && *text == e.text {
            return Some(why.clone());
        }
        // Not all that is shown can be typed, such as the name of a type that is only declared.
        if e.text.trim().is_empty() || f.same(&e.text) {
            return None;
        }
        match part {
            Part::Value => value(types, row, e).err(),
            Part::Size => size(&e.text).err(),
            Part::Address => offset(&e.text).err(),
            Part::Type if f.offers.1.is_empty() => parse::expr(&e.text, types).err(),
            _ => None,
        }
    };
    let error = wrong(&e, &f);
    if error.is_some() {
        ui.painter().rect(rect, 5.0, BG(), Stroke::new(1.0, ERROR()), StrokeKind::Inside);
    } else {
        accent_outline(ui.painter(), rect, 5.0, 1.0, BG());
    }
    let (hint, code) = match part {
        Part::Name => ("Name", true),
        Part::Value => ("Value", true),
        Part::Type => ("Type", true),
        Part::Comment => ("Comment", false),
        Part::Address => ("Offset", true),
        Part::Size => ("Bytes", true),
    };
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    // Rows are lower than a field usually is.
    u.spacing_mut().interact_size.y = 0.0;
    let font = if code { mono(11.5) } else { theme::ui(11.5) };
    let field = TextEdit::singleline(&mut e.text).id(id).font(font.clone()).text_color(TEXT()).hint_text(egui::RichText::new(hint).color(FAINT()).font(font));
    let resp = u.add(field.frame(egui::Frame::NONE).margin(egui::Margin::ZERO).align(Align2::LEFT_CENTER).desired_width(inner.width()));
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
    }
    if resp.changed() {
        f.pick = None;
    }
    if let Some(why) = error {
        resp.show_tooltip_text(egui::RichText::new(why).color(ERROR()));
    }

    // ---- What it may be ----
    let (mut enter, mut held) = (submitted(ui, &resp), false);
    if part == Part::Type {
        if f.offers.0 != e.text {
            f.offers = (e.text.clone(), offers(types, &e.text));
        }
        let sel = picked(&f, &e.text, types);
        let (chosen, over, by_hand) = suggest(ui, rect, &f.offers.1, sel);
        held = over;
        if by_hand {
            actions.push(Action::Class(Act::Show(row.class.to_string())));
            return shut(&ctx);
        }
        if let Some(i) = chosen.or(sel.filter(|_| enter || on.is_some())) {
            e.text = f.offers.1[i].0.clone();
            enter = true;
        }
    }

    // ---- What becomes of it ----
    if escape {
        return shut(&ctx);
    }
    if enter || on.is_some() {
        // Until it is known whether it can be that, and if it cannot, one goes on typing.
        resp.request_focus();
        let same = f.same(&e.text);
        let bytes = if part == Part::Value && !same { value(types, row, &e) } else { Ok(vec![]) };
        let fine = wrong(&e, &f).is_none() && !(e.text.trim().is_empty() && matches!(part, Part::Size | Part::Address));
        if let (Ok(bytes), true) = (bytes, fine) {
            ctx.data_mut(|d| d.insert_temp(typed_id(), Some(Typed { row: row.clone(), cell: e.cell.clone(), text: e.text.clone(), same: same && !f.count, bytes, on })));
            ctx.request_repaint();
        }
    } else if resp.lost_focus() {
        if !held {
            // Somebody clicked elsewhere, and did not mean to write anything.
            return shut(&ctx);
        }
        resp.request_focus();
    }
    ctx.data_mut(|d| d.insert_temp(id, f));
    s.editing = Some(e);
    true
}

fn shut(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove::<Field>(field_id()));
    ctx.request_repaint();
    false
}

/// Give the field the keyboard with all of it selected, or with only the number between the brackets.
fn select(ctx: &Context, id: Id, text: &str, count: bool) {
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    let number = text.rfind('[').zip(text.rfind(']')).filter(|(a, b)| count && a < b);
    let range = number.map_or(CCursorRange::select_all_str(text), |(a, b)| {
        let at = |n: usize| CCursor::new(text[..n].chars().count());
        CCursorRange::two(at(a + 1), at(b))
    });
    st.cursor.set_char_range(Some(range));
    TextEdit::store_state(ctx, id, st);
    ctx.memory_mut(|m| m.request_focus(id));
}

impl Field {
    /// Whether the text is the one it was opened with.
    fn same(&self, text: &str) -> bool {
        self.from.as_deref() == Some(text)
    }
}

/// The offer that Enter takes: the one chosen, or the first if what somebody typed is no type.
fn picked(f: &Field, text: &str, types: &Types) -> Option<usize> {
    f.pick.or((!text.trim().is_empty() && !f.same(text) && f.offers.0 == text && parse::expr(text, types).is_err()).then_some(0)).filter(|i| *i < f.offers.1.len())
}

/// Types that are what bytes are most often, after those of the user.
fn common<'a>(types: &Types, own: impl Iterator<Item = &'a str>) -> Vec<(String, u64)> {
    own.chain(["int", "uint32_t", "float", "double", "bool", "uint8_t", "uint64_t", "char[16]", "void *"]).filter_map(|n| Some((n.to_string(), types.size_of(&parse::expr(n, types).ok()?)))).collect()
}

/// Types whose names begin with what is typed, then those that have it somewhere. The stars and numbers
/// behind it stay.
fn offers(types: &Types, text: &str) -> Vec<(String, u64)> {
    // As people write them. The list of all has them under every other name as well.
    const PLAIN: [&str; 15] = ["int", "float", "double", "bool", "char", "wchar_t", "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t", "void"];
    let end = text.find(['*', '[']).unwrap_or(text.len());
    let (core, tail) = (text[..end].trim(), text[end..].trim());
    if core.is_empty() {
        let mut all = common(types, std::iter::empty());
        all.truncate(OFFERS);
        return all;
    }
    let mut out: Vec<(String, u64)> = vec![];
    let mut add = |name: &str, tail: &str| {
        let ty = format!("{name}{}{tail}", if tail.starts_with('*') { " " } else { "" });
        if out.len() < OFFERS && !out.iter().any(|o| o.0 == ty) && let Ok(t) = parse::expr(&ty, types) {
            out.push((ty, types.size_of(&t)));
        }
        out.len() >= OFFERS
    };
    let defs = || types.libs.iter().flat_map(|l| l.defs.iter()).map(|d| &*d.name).filter(|n| n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':'));
    let starts = |n: &str| n.len() >= core.len() && n.as_bytes()[..core.len()].eq_ignore_ascii_case(core.as_bytes());
    let class = |n: &str| types.get(n).is_some_and(|d| matches!(d.kind, Kind::Struct(_) | Kind::Union(_)));
    let own = types.libs.iter().filter(|l| l.name == "Yours").flat_map(|l| l.defs.iter()).map(|d| &*d.name).filter(|n| starts(n));
    for n in defs().filter(|n| n.eq_ignore_ascii_case(core)).chain(own).filter(|n| class(n)) {
        // One is in another more often by a pointer.
        add(n, tail);
        if tail.is_empty() {
            add(n, "*");
        }
    }
    let base = || PLAIN.into_iter().chain(parse::builtins(types.ptr()).map(|b| b.0));
    let full = base().filter(|n| starts(n)).any(|n| add(n, tail)) || defs().filter(|n| starts(n)).any(|n| add(n, tail));
    // One letter is in all of them.
    if !full && core.len() > 1 {
        let has = |n: &str| n.as_bytes().windows(core.len()).any(|w| w.eq_ignore_ascii_case(core.as_bytes()));
        defs().filter(|n| has(n)).any(|n| add(n, tail));
    }
    out
}

/// The list below the field. Returns the one that was clicked, whether the pointer is over the list, and
/// whether the text is wanted instead.
fn suggest(ui: &Ui, field: Rect, all: &[(String, u64)], sel: Option<usize>) -> (Option<usize>, bool, bool) {
    let (mut chosen, mut text) = (None, false);
    let ctx = ui.ctx().clone();
    let popup = zoom::steady(&ctx, || {
        let p = Popup::new(field_id().with("offers"), ctx.clone(), field, ui.layer_id()).kind(PopupKind::Popup).open(true).gap(4.0);
        p.close_behavior(PopupCloseBehavior::IgnoreClicks).show(|ui| {
            ui.set_width(290.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, (ty, n)) in all.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::CLICK);
                if sel == Some(i) || resp.hovered() {
                    ui.painter().rect_filled(r, 5.0, if sel == Some(i) { LINE() } else { HOVER() });
                }
                let y = r.center().y;
                let end = if *n > 0 { text_right(ui, pos2(r.right() - 8.0, y), &plural(*n, "byte", "bytes"), theme::ui(11.5), FAINT()) } else { r.right() };
                text_at(ui, pos2(r.left() + 8.0, y), ty, mono(11.5), if sel == Some(i) { TEXT() } else { mix(DIM(), TEXT(), 0.6) }, end - r.left() - 16.0);
                resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, sel == Some(i), ty.as_str()));
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    chosen = Some(i);
                }
            }
            if !all.is_empty() {
                ui.add_space(3.0);
                hline(ui);
                ui.add_space(3.0);
            }
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::hover());
            text_at(ui, pos2(r.left() + 8.0, r.center().y), "An enum, a union or bits are written in the text", theme::ui(11.5), FAINT(), r.width() - 16.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
            let g = ui.painter().layout_no_wrap("Show the text".into(), theme::ui(11.5), LINK());
            let link = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g.size());
            let resp = ui.interact(link.expand2(vec2(4.0, 3.0)), field_id().with("text"), Sense::CLICK).on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().galley(link.min, g, LINK());
            resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, "Show the text"));
            text = resp.clicked();
        })
    });
    let over = popup.is_some_and(|p| p.response.contains_pointer() || ctx.input(|i| i.pointer.interact_pos()).is_some_and(|at| p.response.rect.contains(at)));
    (chosen, over, text)
}

// ---------------------------------------------------------------- Taking it

/// Once a frame, before anything is drawn: do what the menus asked for, and take what was typed.
pub(super) fn tend(app: &mut App, ctx: &Context) {
    for what in ctx.data_mut(|d| d.remove_temp::<Vec<Do>>(asked_id())).unwrap_or_default() {
        keys::carry_out(app, ctx, what);
        // The menu had the keyboard, and it goes back to the row unless something else is shown now.
        let elsewhere = matches!(what, Do::Declaration | Do::Alike | Do::Enter) || app.classes.pane.editing.is_some();
        app.classes.pane.entered |= !elsewhere && ctx.memory(|m| m.focused()).is_none();
    }
    // Another file or object has rows of its own, perhaps with the same offsets, and none of them was meant.
    if app.classes.pane.editing.is_some() && ctx.data(|d| d.get_temp::<Field>(field_id())).and_then(|f| f.place).is_some_and(|p| place(app) != Some(p)) {
        app.classes.pane.editing = None;
        ctx.data_mut(|d| d.remove_temp::<Option<Typed>>(typed_id()));
        shut(ctx);
    }
    let armed = app.debug.view().map_or(vec![], |v| v.breakpoints.iter().filter(|b| !b.spec.quiet && !b.spec.trigger.runs()).filter_map(|b| b.address).collect());
    menu::arm(ctx, armed);
    if let Some((row, part, on)) = ctx.data_mut(|d| d.remove_temp::<Option<(Row, Part, bool)>>(beside_id())).flatten() {
        // It may be another one by now, such as a pointer.
        let rows = keys::plan(app);
        let bare = |k: &Key| k.0.trim_end_matches('>').to_string();
        let new = rows.find(&row.key).or_else(|| (0..rows.len()).find(|i| bare(&rows.row(*i).key) == bare(&row.key)));
        let row = new.map_or(row, |i| rows.row(i));
        // Behind the last one is the row itself.
        if beside(app, ctx, &row, Some(part), on).is_err() {
            leave(app, ctx);
        }
    }
    if let Some(t) = ctx.data_mut(|d| d.remove_temp::<Option<Typed>>(typed_id())).flatten() {
        answer(app, ctx, t);
    }
    // Its row was scrolled away or its pane is gone, and with it the keyboard.
    if app.classes.pane.editing.is_some() {
        let drawn = ctx.data(|d| d.get_temp::<Field>(field_id())).map_or(0, |f| f.drawn);
        if ctx.cumulative_pass_nr() > drawn + GONE {
            leave(app, ctx);
        }
    }
}

/// Close the field, and give the keyboard back to the row.
fn leave(app: &mut App, ctx: &Context) {
    let had = ctx.memory(|m| m.focused()).is_none_or(|f| f == field_id());
    app.classes.pane.editing = None;
    app.classes.pane.entered |= had;
    shut(ctx);
}

fn answer(app: &mut App, ctx: &Context, t: Typed) {
    let Some(e) = app.classes.pane.editing.clone().filter(|e| e.cell == t.cell) else { return };
    let made = if t.row.locked == Some(rows::CALL) && t.cell.what == Part::Name {
        keys::call_it(app, ctx, &t.row, t.text.trim()).map(|_| None)
    } else {
        meant(app, &t, &e)
    };
    let made = made.and_then(|act| {
        if let Some(act) = act.as_ref().filter(|a| !matches!(a, Act::Write(_))) {
            commit::trial(app, act)?;
        }
        Ok(act)
    });
    match made {
        Err(why) => {
            let mut f: Field = ctx.data(|d| d.get_temp(field_id())).unwrap_or_default();
            f.wrong = Some((t.text, why));
            ctx.data_mut(|d| d.insert_temp(field_id(), f));
            ctx.request_repaint();
        }
        Ok(act) => {
            let here = app.classes.pane.focus.as_ref() == Some(&t.row.key);
            if let Some(act) = act {
                commit::act(app, ctx, act);
            }
            let mut row = t.row;
            // The row may have another key with another name.
            if let Some(k) = app.classes.pane.focus.clone().filter(|_| here) {
                row.key = k;
            }
            leave(app, ctx);
            // While somebody has to choose, the next key is the answer.
            if let Some(on) = t.on.filter(|_| app.classes.pane.choice.is_none() && !t.cell.key.0.is_empty()) {
                app.classes.pane.entered = false;
                ctx.data_mut(|d| d.insert_temp(beside_id(), Some((row, t.cell.what, on))));
            }
        }
    }
}

/// What to do about what was typed. Nothing if it is what was there.
fn meant(app: &mut App, t: &Typed, e: &Editing) -> Result<Option<Act>, String> {
    let (text, row) = (t.text.trim(), &t.row);
    let site = keys::site(app).ok_or("The file was closed")?;
    let on_row = |s: &Pane, op: Op| keys::change(s, site.object.as_ref().map(|o| &*o.at), std::slice::from_ref(row), vec![op], "").map(Some);
    let s = &app.classes.pane;
    if t.cell.key.0.is_empty() {
        if t.same {
            return Ok(None);
        }
        let class = keys::open_class(app)?;
        if t.cell.what == Part::Name {
            return if text.is_empty() { Err("A class needs a name".into()) } else { Ok((text != class).then(|| Act::RenameClass { old: class, new: text.into() })) };
        }
        let was = commit::read(app, site.doc).and_then(|y| y.class(&class).ok()).map(|c| c.size).ok_or("There is no such class any more")?;
        let n = size(text)?;
        return Ok((n != was).then(|| Act::Change { class, ops: vec![Op::Resize(n)], expect: Expect { size: Some(was), pieces: vec![] }, say: "" }));
    }
    // The bytes and the declaration may be others by now, and nobody said that they should not be.
    if t.same && ORDER.contains(&t.cell.what) {
        return Ok(None);
    }
    match t.cell.what {
        Part::Name if text == name(row) => Ok(None),
        Part::Name => on_row(s, Op::Rename { at: row.at.clone(), name: text.into() }),
        Part::Comment if text == &*row.comment => Ok(None),
        Part::Comment => on_row(s, Op::Comment { at: row.at.clone(), text: text.into() }),
        Part::Type if text == written(row) => Ok(None),
        Part::Type if text.is_empty() => on_row(s, Op::Unknown { from: row.at.offset, len: row.at.len }),
        Part::Type => on_row(s, Op::Type { at: row.at.clone(), ty: text.into(), over: Over::Refuse }),
        Part::Size => on_row(s, Op::Insert { at: row.at.offset, len: size(text)? }),
        Part::Value => Ok(e.pinned.clone().map(|p| Act::Write(Pinned { is: t.bytes.clone(), ..p }))),
        Part::Address => {
            let to = offset(text)?;
            let rows = keys::plan(app);
            // The row that has this byte, of the object itself and not of what it points to. The filter may have
            // left it out.
            let at = rows.around(to).ok_or("There is no such offset")?;
            if to >= at.offset.saturating_add(at.at.len.max(1)) {
                return Err(format!("It ends at {:X}", at.offset + at.at.len));
            }
            let s = &mut app.classes.pane;
            if rows.find(&at.key).is_none() {
                s.filter.clear();
                s.since = None;
            }
            (s.focus, s.anchor) = (Some(at.key), None);
            s.selected.clear();
            Ok(None)
        }
    }
}
