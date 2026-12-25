//! What the assistant can do in hexed: the tools as the services are told about them. `ui::assistant` carries
//! them out.
use super::permit::Area;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Type {
    Text,
    Number,
    Flag,
    OneOf(&'static [&'static str]),
}

#[derive(PartialEq, Debug)]
pub struct Param {
    pub name: &'static str,
    pub ty: Type,
    pub about: &'static str,
    pub need: bool,
}

#[derive(PartialEq, Debug)]
pub struct Tool {
    pub name: &'static str,
    /// For the user, as in "Allow hexed's assistant to …".
    pub label: &'static str,
    pub area: Area,
    /// For the assistant.
    pub about: &'static str,
    pub params: &'static [Param],
}

const fn need(name: &'static str, ty: Type, about: &'static str) -> Param {
    Param { name, ty, about, need: true }
}
const fn may(name: &'static str, ty: Type, about: &'static str) -> Param {
    Param { name, ty, about, need: false }
}
const fn tool(name: &'static str, label: &'static str, area: Area, about: &'static str, params: &'static [Param]) -> Tool {
    Tool { name, label, area, about, params }
}

use Type::*;

const AT: &str = "Address: 0x-number, name, or expression such as main+0x20, rip, [rsp+8], \"kernel32!CreateFileW\". `offset:0x200` means an offset in the open file. Leave out for the user's cursor";
const WAIT: Param = may("seconds", Number, "How long to wait for the program to stop, 20 if left out, at most 600. If it still runs then, it goes on running");
const FILTER: Param = may("filter", Text, "Only those that contain this, without regard to case");
const CLASS: Param = need("class", Text, "Its name, as `list_classes` has it");
const CHANGES: &str = "One change in each line. They are carried out from top to bottom, so each is about the class as those above it leave it. Offsets and numbers of bytes are HEXADECIMAL. Lengths of arrays are as in C: `[16]` is decimal, `[0x10]` hexadecimal.
`+18 int health // current hit points` says what is at +18, as a field in C. Its name and comment can be left out and then stay as they are
`+18 // current hit points` changes only the comment, and nothing behind `//` takes it away
`+20 unknown 8` makes 8 bytes unknown again. Nothing moves
`insert +30 8` and `remove +30 8` make room and take it away. Everything behind moves
A field never covers another: make that one unknown first, or insert room";
const FROM: Param = may("skip", Number, "How many to leave out at the start, to page through a long list");

/// Every tool, by area.
pub static ALL: &[Tool] = &[
    // ---- Look
    tool("state", "look at the state", Area::Look, "What is open and what is going on: files, the cursor and selection, the debugged program, why it stopped, the instruction it is at, registers and the calls that led there. Start here when you are not sure.", &[]),
    tool("file_info", "read the headers", Area::Look, "About the active file: format, processor, base, entry point, sections, and what hexed noticed about it (packers, checks, libraries). Also all C declarations of the user.", &[]),
    tool("read_memory", "read bytes", Area::Look, "Bytes as hex and text, from the debugged program if it has that address, or else from the open file.", &[may("at", Text, AT), may("count", Number, "How many bytes, 256 if left out, at most 4096")]),
    tool("read_type", "read a value", Area::Look, "Read memory as a C type and list its fields with their values. Knows the types of Windows, of the PDB, and those the user or you declared.", &[need("at", Text, AT), need("type", Text, "Such as `PEB`, `char*`, `uint32_t[8]`, `struct Player`")]),
    tool("evaluate", "work out expressions", Area::Look, "Work out an expression in the state of the program. Numbers are HEXADECIMAL, 0n10 is decimal. Knows registers, names, modules, `[x]`, `dword [x]`, `x:Type.field`, `text(x)`, `arg(1)`, `result`, `error`, comparisons, && and ||.", &[need("expression", Text, "Such as `text(rcx)`, `dword [rsp+20] == 5`")]),
    tool("disassemble", "read code", Area::Look, "Instructions with names, comments and where they lead.", &[may("at", Text, AT), may("count", Number, "How many instructions, 40 if left out, at most 300"), may("function", Flag, "From the start of the function that `at` is in")]),
    tool("decompile", "read pseudocode", Area::Look, "The function around an address as C. Best way to understand a function. Names and types that you or the user set are in it.", &[may("at", Text, AT)]),
    tool("symbols", "list names", Area::Look, "Functions, imports, exports and other names of the active file.", &[FILTER, may("kind", OneOf(&["any", "function", "import", "export", "data"]), "Which names"), FROM]),
    tool("strings", "list texts", Area::Look, "Texts in the active file with their addresses. Follow up with `references` to find the code that uses one.", &[FILTER, FROM]),
    tool("search", "search", Area::Look, "Find bytes or text in the active file.", &[need("pattern", Text, "Hex such as `48 8B ?? 05`, or the text"), may("as", OneOf(&["hex", "text", "utf16", "regex"]), "What the pattern is, hex if left out"), may("in", OneOf(&["file", "memory"]), "`memory` searches the debugged program, which can take long. `file` if left out"), FROM]),
    tool("references", "find references", Area::Look, "Every place in the active file that leads to an address: calls, jumps, pointers and uses of data.", &[may("at", Text, AT)]),
    tool("registers", "read registers", Area::Look, "Registers of the stopped thread.", &[may("all", Flag, "Also segments, floating point, vectors and debug registers")]),
    tool("stack", "read the stack", Area::Look, "The calls that led here, and the values at the stack pointer with what they point to.", &[may("count", Number, "How many values, 24 if left out, at most 256")]),
    tool("threads", "list threads", Area::Look, "Threads of the program and where each stands.", &[]),
    tool("modules", "list modules", Area::Look, "What is loaded into the program, and where.", &[FILTER]),
    tool("memory_map", "read the memory map", Area::Look, "Regions of memory with their protection.", &[may("filter", OneOf(&["any", "image", "private", "stack", "heap", "mapped", "executable"]), "Only these"), FROM]),
    tool("breakpoints", "list breakpoints", Area::Look, "All breakpoints with their numbers, conditions and how often each was reached.", &[]),
    tool("log", "read the log", Area::Look, "What the program did lately: stops, exceptions, modules, debug output, and what breakpoints that log have written.", &[may("count", Number, "How many lines, 60 if left out, at most 400"), FILTER]),
    tool("wait_for_stop", "wait", Area::Look, "Wait until the running program stops or ends.", &[WAIT]),
    tool("list_classes", "list classes", Area::Look, "The structures that the user and you have written, with their sizes, and the objects that are open in Classes. With a filter also those of Windows and the debug information.", &[FILTER, FROM]),
    tool("read_class", "read a class", Area::Look, "What is where in a class: offset, type, name and comment, and the values of an object of it. For bytes that nobody knows yet it says what they may be.", &[CLASS, may("at", Text, "Address of the object, as for other tools: 0x-number, name, or expression such as [rsp+8]. The one that is open in Classes if left out"), FROM]),
    // ---- Show
    tool("go_to", "move the cursor", Area::Show, "Show the user an address: moves the cursor and the views. Do this when you talk about a place.", &[need("at", Text, AT), may("count", Number, "Select this many bytes")]),
    tool("show_view", "bring up a view", Area::Show, "Bring up one of hexed's views.", &[need("view", OneOf(&["bytes", "disassembly", "pseudocode", "inspector", "structure", "symbols", "strings", "search", "types", "insights", "registers", "stack", "calls", "breakpoints", "threads", "modules", "memory", "log", "variables", "classes"]), "Which one")]),
    tool("switch_file", "switch to an open file", Area::Show, "Make another open file the active one. The other tools work on the active file.", &[need("file", Text, "Its name or number, as `state` lists them")]),
    // ---- Note
    tool("rename", "name an address", Area::Note, "Name a function or data. The name shows everywhere, also in pseudocode. An empty name takes yours back.", &[need("at", Text, AT), need("name", Text, "The new name")]),
    tool("comment", "write a comment", Area::Note, "Write a comment at an address. Empty takes it away.", &[need("at", Text, AT), need("text", Text, "The comment")]),
    tool("set_type", "say what data is", Area::Note, "Say what type of data lies at an address.", &[need("at", Text, AT), need("type", Text, "A C type"), may("name", Text, "A name for it")]),
    tool("set_prototype", "set a prototype", Area::Note, "Set the C prototype of a function, which makes its pseudocode and that of its callers better. Empty takes it back.", &[need("at", Text, AT), need("prototype", Text, "Such as `int check(const char* key, int length)`")]),
    tool("declare_types", "declare types", Area::Note, "Add C declarations (struct, union, enum, typedef) to those of the user, which are kept with the debugged program or else with the active file. `file_info` shows them. To work on the fields of a structure use `edit_class`. One with the same name replaces the old one only if you repeat all with `replace`.", &[need("source", Text, "The C text"), may("replace", Flag, "Replace all the user's declarations instead of adding to them")]),
    tool("bookmark", "set a bookmark", Area::Note, "Bookmark a place.", &[need("at", Text, AT), need("name", Text, "What to call it"), may("count", Number, "How many bytes")]),
    tool("edit_class", "change a class", Area::Note, "Change the fields of a class, or make the class if there is none of this name. All of it is done or nothing, and other classes keep their layout. Good for working out a structure step by step: start with what you know, look with `read_class`, and name what you find.", &[need("class", Text, "Its name. A new one needs a name that C allows"), may("changes", Text, CHANGES), may("size", Number, "How many bytes it has in the end, in DECIMAL: 48 for 0x30. Left out, it is as large as its fields need")]),
    tool("rename_class", "rename a class", Area::Note, "Give a class another name, wherever it is used.", &[CLASS, need("name", Text, "The new name")]),
    tool("remove_class", "remove a class", Area::Note, "Remove a class from the user's declarations. Not possible while another one holds it.", &[CLASS]),
    tool("add_object", "open an object", Area::Note, "Open an object in Classes, where the user sees its fields with their values as they change. One that is open already comes to the front.", &[need("at", Text, "Its address. Best an expression that finds it again in the next run, such as [game.exe+3010]"), may("class", Text, "What it is, as a C type. Left out, its bytes are shown as unknown")]),
    // ---- Points
    tool("set_breakpoint", "set a breakpoint", Area::Points, "Stop, or write a line into the log, when the program gets to an address or touches data. Also works before the program is started. To find who changes a value, use kind `write`.", &[
        need("at", Text, "Address, name such as `main` or \"kernel32!CreateFileW\", or expression"),
        may("kind", OneOf(&["execute", "hardware", "write", "access"]), "`write` and `access` watch data"),
        may("size", Number, "For watching data: how many bytes, 4 if left out"),
        may("condition", Text, "Stop only when this holds, such as `rcx == 5 && [rsp+8] != 0`. Numbers are hexadecimal"),
        may("log", Text, "Do not stop but write this into the log, with expressions in braces: `key={text(rcx)} n={edx}`. `auto` writes the call with its arguments"),
        may("once", Flag, "Remove it when it is reached"),
    ]),
    tool("change_breakpoint", "change a breakpoint", Area::Points, "Turn a breakpoint on or off, or change its condition.", &[need("number", Number, "As `breakpoints` lists it"), may("enabled", Flag, "On or off"), may("condition", Text, "The new condition, empty for none")]),
    tool("remove_breakpoint", "remove a breakpoint", Area::Points, "Remove a breakpoint.", &[need("number", Number, "As `breakpoints` lists it")]),
    // ---- Run
    tool("continue", "continue the program", Area::Run, "Let the stopped program run until something stops it.", &[WAIT, may("pass_exception", Flag, "Give the exception it stopped at to the program instead of swallowing it")]),
    tool("pause", "pause the program", Area::Run, "Stop the running program where it is.", &[]),
    tool("step", "step", Area::Run, "Step the stopped program. `into` follows calls, `over` does not, `out` runs until the function returns.", &[may("how", OneOf(&["into", "over", "out"]), "`over` if left out"), may("count", Number, "How many steps, at most 200. Ends early at a breakpoint or exception"), WAIT]),
    tool("run_to", "run to an address", Area::Run, "Let the program run until it gets to an address.", &[need("at", Text, AT), WAIT]),
    tool("run_until", "run until something holds", Area::Run, "Step the program, fast but far slower than running, until an expression holds.", &[need("expression", Text, "Such as `eax == 0` or `changed([rsp+28])`"), WAIT]),
    tool("run_to_own_code", "run back to the program's own code", Area::Run, "Let it run until it is back in the code of the program itself, out of the libraries of Windows.", &[WAIT]),
    tool("select_thread", "select a thread", Area::Run, "Choose the thread that registers, stack and steps are about.", &[need("thread", Number, "Its id")]),
    // ---- Change
    tool("set_register", "change a register", Area::Change, "Change a register or a flag (zf, cf, …) of the stopped thread.", &[need("register", Text, "Such as rax, eflags, zf, xmm0"), need("value", Text, "A number or expression. Numbers are hexadecimal")]),
    tool("write_memory", "write memory", Area::Change, "Write into the memory of the debugged program. Give exactly one of `bytes`, `text` and `assembly`.", &[need("at", Text, AT), may("bytes", Text, "Hex, such as `90 90`"), may("text", Text, "Written as it is, without an end"), may("wide", Flag, "Write `text` as UTF-16"), may("assembly", Text, "Instructions, separated by `;`. The rest of the last instruction that was there is filled up with nop")]),
    tool("go_on_from", "move the next instruction", Area::Change, "Let the thread go on from another address, without running what is between. The stack stays as it is.", &[need("at", Text, AT)]),
    tool("skip_instruction", "skip an instruction", Area::Change, "Do not run the next instruction. For a call, pretend that it returned a value.", &[may("value", Text, "What the call returns. Numbers are hexadecimal")]),
    // ---- Edit
    tool("patch_file", "change bytes of the file", Area::Edit, "Change bytes of the active file. The file on disk stays as it is until the user saves. Give exactly one of `bytes`, `text` and `assembly`.", &[need("at", Text, AT), may("bytes", Text, "Hex, such as `90 90`"), may("text", Text, "Written as it is, without an end"), may("wide", Flag, "Write `text` as UTF-16"), may("assembly", Text, "Instructions, separated by `;`. The rest of the last instruction that was there is filled up with nop")]),
    tool("undo_patch", "take back a change", Area::Edit, "Take back the last change to the active file.", &[]),
    // ---- Start
    tool("launch", "start the program", Area::Start, "Run the active file under the debugger. This runs it for real, with the user's rights.", &[may("arguments", Text, "Its command line"), may("stop_at", OneOf(&["entry", "main", "loader", "never"]), "Where to stop first, `entry` if left out"), WAIT]),
    tool("restart", "restart the program", Area::Start, "Start the program again as it was started last. Breakpoints stay.", &[WAIT]),
    tool("stop_program", "end the program", Area::Start, "End the debugged program.", &[]),
    tool("detach", "let the program go", Area::Start, "Let the program run on without the debugger.", &[]),
    tool("processes", "list running programs", Area::Start, "Programs that run on this computer and can be attached to.", &[FILTER]),
    tool("attach", "attach to a program", Area::Start, "Attach the debugger to a running program.", &[need("process", Number, "Its id"), WAIT]),
    // ---- Open
    tool("open_file", "open a file", Area::Open, "Open another file from the disk.", &[need("path", Text, "The whole path")]),
];

pub fn find(name: &str) -> Option<&'static Tool> {
    ALL.iter().find(|t| t.name == name)
}

/// What every tool that has to be asked about takes as well.
pub const WHY: &str = "why";

impl Tool {
    /// Its arguments as JSON Schema.
    pub fn schema(&self) -> Value {
        let mut fields = Map::new();
        for p in self.params {
            let v = match p.ty {
                Text => json!({"type": "string", "description": p.about}),
                Number => json!({"type": "integer", "description": p.about}),
                Flag => json!({"type": "boolean", "description": p.about}),
                OneOf(all) => json!({"type": "string", "enum": all, "description": p.about}),
            };
            fields.insert(p.name.into(), v);
        }
        if !matches!(self.area, Area::Look | Area::Show) {
            fields.insert(WHY.into(), json!({"type": "string", "description": "One short sentence for the user, who may be asked to allow this: what it is good for"}));
        }
        let need: Vec<&str> = self.params.iter().filter(|p| p.need).map(|p| p.name).collect();
        json!({"type": "object", "properties": fields, "required": need})
    }

    /// Put arguments right that are meant well: numbers and flags as text, or numbers as names. `Err` says
    /// what is wrong, for the assistant.
    pub fn check(&self, args: &Value) -> Result<Map<String, Value>, String> {
        let Value::Object(given) = args else { return Err("The arguments were not valid JSON. Try again".into()) };
        let mut out = Map::new();
        for p in self.params {
            let v = given.get(p.name).filter(|v| !v.is_null());
            let Some(v) = v else {
                if p.need {
                    return Err(format!("`{}` is missing: {}", p.name, p.about));
                }
                continue;
            };
            let wrong = |what: &str| format!("`{}` must be {what}", p.name);
            let v = match (p.ty, v) {
                (Text, Value::String(_)) | (Flag, Value::Bool(_)) => v.clone(),
                // An address that was counted out, and not typed.
                (Text, Value::Number(n)) => n.as_u64().map_or(n.to_string(), |n| format!("0x{n:X}")).into(),
                (Text, _) => return Err(wrong("a text")),
                (Number, Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 1e15).map(|f| f as u64)).ok_or(wrong("a whole number that is not negative"))?.into(),
                (Number, Value::String(s)) => {
                    let s = s.trim();
                    s.strip_prefix("0x").map_or_else(|| s.parse(), |h| u64::from_str_radix(h, 16)).map_err(|_| wrong("a whole number"))?.into()
                }
                (Number, _) => return Err(wrong("a whole number")),
                (Flag, Value::String(s)) if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") => s.eq_ignore_ascii_case("true").into(),
                (Flag, _) => return Err(wrong("true or false")),
                (OneOf(all), Value::String(s)) if s.is_empty() && !p.need => {
                    let _ = all;
                    continue;
                }
                (OneOf(all), v) => all.iter().find(|a| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(a))).map(|a| Value::from(*a)).ok_or_else(|| wrong(&format!("one of {}", all.join(", "))))?,
            };
            out.insert(p.name.into(), v);
        }
        if let Some(name) = given.keys().find(|k| *k != WHY && !self.params.iter().any(|p| p.name == *k)) {
            return Err(format!("There is no `{name}`. This tool takes: {}", self.params.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_described_and_named_once() {
        for (i, t) in ALL.iter().enumerate() {
            assert!(ALL[..i].iter().all(|x| x.name != t.name && x.label != t.label), "{}", t.name);
            assert!(t.name.len() < 40 && t.name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "{}", t.name);
            assert!(!t.about.is_empty() && t.schema()["type"] == "object");
            assert_eq!(t.schema()["properties"].get(WHY).is_some(), !matches!(t.area, Area::Look | Area::Show));
        }
    }

    #[test]
    fn arguments_are_put_right_or_refused() {
        let t = find("read_memory").unwrap();
        let ok = |v: Value| Value::from(t.check(&v).unwrap());
        assert_eq!(ok(json!({"at": 4096, "count": "0x20"})), json!({"at": "0x1000", "count": 32}));
        assert_eq!(ok(json!({"at": null, "count": 16.0})), json!({"count": 16}));
        for bad in [json!({"count": -1}), json!({"count": "many"}), json!({"at": []}), json!("{\"at\""), json!({"adress": "main"})] {
            assert!(t.check(&bad).is_err(), "{bad}");
        }
        assert!(find("rename").unwrap().check(&json!({"at": "main"})).unwrap_err().contains("`name` is missing"));
        let step = find("step").unwrap();
        assert_eq!(Value::from(step.check(&json!({"how": "Into", "why": "to look"})).unwrap()), json!({"how": "into"}));
        assert!(step.check(&json!({"how": "sideways"})).unwrap_err().contains("into, over, out"));
    }
}
