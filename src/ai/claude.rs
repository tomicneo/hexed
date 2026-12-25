//! Claude Code without its window: `claude -p`, with the account it is signed in to.
//!
//! hexed starts the program that the user has installed and never sees how that signs in. The program gets
//! hexed's tools and none of its own, no settings and no other servers, so that hexed's rules are the only way
//! to anything.
use super::{Answer, Call, Event, Order, Out, TICK, Turn, Usage, chat::count, mcp::Server, secret, sse::Lines};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

/// Under which it knows hexed's tools.
const SERVER: &str = "hexed";
const TOKEN: &str = "HEXED_ASSISTANT_TOKEN";
/// What a Claude Code that hexed may have been started from tells its own children.
const NOT_OURS: [&str; 7] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN", "CLAUDE_CODE_SSE_PORT"];

/// The program, from where the user says it is or else from where it usually is.
pub fn find(path: &str) -> Option<PathBuf> {
    let path = path.trim().trim_matches('"');
    if !path.is_empty() {
        return Some(PathBuf::from(path)).filter(|p| p.is_file());
    }
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|p| p.is_absolute()).collect()).unwrap_or_default();
    folders.extend(home.map(|h| h.join(".local").join("bin")));
    folders.extend(roaming.map(|r| r.join("npm")));
    folders.iter().find_map(|f| names.iter().map(|n| f.join(n)).find(|p| p.is_file()))
}

/// Files for one run, gone when it is over.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Option<Self> {
        let p = std::env::temp_dir().join(format!("hexed-assistant-{}", secret::token()?));
        fs::create_dir(&p).ok()?;
        Some(Self(p))
    }
    fn write(&self, name: &str, text: &str) -> io::Result<PathBuf> {
        let p = self.0.join(name);
        fs::write(&p, text)?;
        Ok(p)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The program and all that it starts end together, also if hexed goes first.
struct Tied(Child, #[cfg(windows)] Option<std::os::windows::io::OwnedHandle>);

impl Tied {
    #[cfg(windows)]
    fn new(child: Child) -> Self {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: the job is ours alone, and the limits are as large as we say.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            (!job.is_null()).then(|| {
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32);
                AssignProcessToJobObject(job, child.as_raw_handle());
                OwnedHandle::from_raw_handle(job)
            })
        };
        Self(child, job)
    }
    #[cfg(not(windows))]
    fn new(child: Child) -> Self {
        Self(child)
    }
}

impl Drop for Tied {
    fn drop(&mut self) {
        let _ = self.0.kill();
        #[cfg(windows)]
        drop(self.1.take());
        let _ = self.0.wait();
    }
}

/// How it is called. Nothing in here is a secret: anyone on this computer can read command lines.
fn arguments(order: &Order, system: &Path, config: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--strict-mcp-config", "--disable-slash-commands", "--no-chrome", "--tools", "", "--setting-sources", ""].map(OsString::from).to_vec();
    a.extend(["--mcp-config".into(), config.into(), "--system-prompt-file".into(), system.into()]);
    // Whether a call is allowed is for hexed to say, which asks the user in its own window.
    a.extend(["--allowedTools".into(), format!("mcp__{SERVER}__*").into(), "--permission-mode".into(), "default".into()]);
    for (flag, value) in [("--model", &order.service.model), ("--effort", &order.service.effort)] {
        if !value.trim().is_empty() {
            a.extend([flag.into(), value.trim().into()]);
        }
    }
    if let Some((id, _)) = &order.session {
        a.extend(["--resume".into(), id.into()]);
    }
    a
}

/// What it has to be told: the message, and what was said before that it does not know of.
fn prompt(order: &Order) -> String {
    let known = order.session.as_ref().map_or(0, |s| s.1).min(order.turns.len());
    let new = &order.turns[known..];
    let Some((Turn::User(last), before)) = new.split_last() else { return "Go on".into() };
    if before.is_empty() {
        return last.clone();
    }
    let mut text = String::from("<earlier_conversation>\n");
    for t in before {
        match t {
            Turn::User(t) => text += &format!("User: {t}\n\n"),
            Turn::Assistant { text: t, calls, .. } => {
                if !t.is_empty() {
                    text += &format!("Assistant: {t}\n\n");
                }
                calls.iter().for_each(|c| text += &format!("Assistant used {} {}\n\n", c.name, c.args()));
            }
            // Those can be had again.
            Turn::Results(_) => {}
        }
    }
    format!("{text}</earlier_conversation>\n\n{last}")
}

/// The same without what Claude Code would take for the name of a file to read, should it not have been told to
/// leave those alone. The `@` within a name of C++ stays as it is.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    for c in text.chars() {
        out.push(c);
        if c == '@' && !(before.is_alphanumeric() || matches!(before, '_' | '?' | '$' | '@')) {
            out.push('\u{200B}');
        }
        before = c;
    }
    out
}

pub(super) fn run(order: Order, out: &Out) -> Result<(), String> {
    let program = find(&order.service.url).ok_or(if order.service.url.trim().is_empty() { "Claude Code was not found. Install it, or say in the preferences where it is" } else { "There is no Claude Code at the place that the preferences name" })?;
    let token = secret::token().ok_or("Windows gave no random numbers")?;
    let server = Server::start(out.clone(), token.clone(), order.tools.clone()).map_err(|e| format!("The tools could not be offered to Claude Code: {e}"))?;
    let files = Folder::new().ok_or("Files for Claude Code could not be written")?;
    // It fills in the token itself, from what only it is told.
    let config = json!({"mcpServers": {SERVER: {"type": "http", "url": server.url(), "headers": {"Authorization": format!("Bearer ${{{TOKEN}}}")}}}});
    let broken = |e: io::Error| format!("Files for Claude Code could not be written: {e}");
    let (system, config) = (files.write("system.md", &order.system).map_err(broken)?, files.write("tools.json", &config.to_string()).map_err(broken)?);
    fs::create_dir_all(&order.folder).map_err(broken)?;

    let mut c = Command::new(program);
    c.args(arguments(&order, &system, &config)).current_dir(&order.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    NOT_OURS.iter().for_each(|n| {
        c.env_remove(n);
    });
    c.env(TOKEN, token)
        // A yes can take as long as it takes.
        .env("MCP_TOOL_TIMEOUT", "86400000")
        .env("CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT", "0")
        // All tools are there from the start, instead of behind a search.
        .env("ENABLE_TOOL_SEARCH", "false")
        .env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")
        // A program that is looked at could have `@C:/secret.txt` in it, and that file would come along.
        .env("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = Tied::new(c.spawn().map_err(|e| format!("Claude Code could not be started: {e}"))?);
    let (mut input, mut output, mut errors) = (child.0.stdin.take().unwrap(), child.0.stdout.take().unwrap(), child.0.stderr.take().unwrap());
    let text = plain(&prompt(&order));
    std::thread::spawn(move || input.write_all(text.as_bytes()));
    let complaints = std::thread::spawn(move || {
        let mut all = vec![];
        let _ = errors.by_ref().take(1 << 16).read_to_end(&mut all);
        let _ = io::copy(&mut errors, &mut io::sink());
        String::from_utf8_lossy(&all).into_owned()
    });
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut buf = vec![0; 1 << 16];
        while let Ok(n @ 1..) = output.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let (mut lines, mut reading) = (Lines::default(), Reading::default());
    loop {
        match rx.recv_timeout(TICK) {
            _ if out.stop.is() => return Ok(()),
            Ok(b) => lines.feed(&b, &mut |l| reading.line(l, &mut |e| out.say(e))),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    lines.end(&mut |l| reading.line(l, &mut |e| out.say(e)));
    // It has said all it wants to say. Ending may still take it a moment, which nobody has to wait for.
    if let Some(r) = reading.result {
        return r;
    }
    std::thread::sleep(Duration::from_millis(50));
    drop(child);
    let why = complaints.join().unwrap_or_default();
    let why = why.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it said nothing").to_string();
    Err(format!("Claude Code ended without an answer: {}", why.chars().take(400).collect::<String>()))
}

/// Makes sense of what it prints, one piece of JSON in every line.
#[derive(Default)]
struct Reading {
    /// Some of the answer was said as it came.
    streamed: bool,
    result: Option<Result<(), String>>,
}

impl Reading {
    fn line(&mut self, line: &str, say: &mut dyn FnMut(Event)) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let text = |v: &Value, at: &str| v.pointer(at).and_then(Value::as_str).unwrap_or_default().to_string();
        match text(&v, "/type").as_str() {
            "system" if text(&v, "/subtype") == "init" => {
                say(Event::Session(text(&v, "/session_id")));
                let failed = v.get("mcp_servers").and_then(Value::as_array).into_iter().flatten().any(|s| text(s, "/name") == SERVER && text(s, "/status") == "failed");
                if failed {
                    say(Event::Note("Claude Code could not reach hexed's tools".into()));
                }
            }
            "stream_event" => match (text(&v, "/event/type").as_str(), text(&v, "/event/delta/type").as_str()) {
                ("message_start", _) => self.streamed = false,
                (_, "text_delta") => {
                    self.streamed = true;
                    say(Event::Text(text(&v, "/event/delta/text")));
                }
                (_, "thinking_delta") => say(Event::Thought(text(&v, "/event/delta/thinking"))),
                _ => {}
            },
            // Each piece of an answer comes as a message of its own.
            "assistant" => {
                for c in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                    match text(c, "/type").as_str() {
                        "text" => {
                            let t = text(c, "/text");
                            if !self.streamed {
                                say(Event::Text(t.clone()));
                            }
                            say(Event::Turn(Turn::Assistant { text: t, calls: vec![], raw: None }));
                        }
                        "tool_use" => {
                            let name = text(c, "/name");
                            let name = name.strip_prefix(&format!("mcp__{SERVER}__")).unwrap_or(&name).to_string();
                            let call = Call { id: text(c, "/id"), name, args: c.get("input").cloned().unwrap_or_default() };
                            say(Event::Turn(Turn::Assistant { text: String::new(), calls: vec![call], raw: None }));
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                for c in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten().filter(|c| text(c, "/type") == "tool_result") {
                    let parts = c.get("content").and_then(Value::as_array).into_iter().flatten().map(|p| text(p, "/text")).collect::<String>();
                    let error = c.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    say(Event::Turn(Turn::Results(vec![(text(c, "/tool_use_id"), Answer { text: if parts.is_empty() { text(c, "/content") } else { parts }, error })])));
                }
            }
            "result" => {
                let u = v.get("usage").unwrap_or(&Value::Null);
                let cached = count(u, "/cache_read_input_tokens");
                let input = count(u, "/input_tokens") + count(u, "/cache_creation_input_tokens") + cached;
                say(Event::Usage(Usage { input, cached, output: count(u, "/output_tokens"), cost: v.get("total_cost_usd").and_then(Value::as_f64).unwrap_or(0.0) }));
                let bad = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                let errors = v.get("errors").and_then(Value::as_array).map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(". ")).unwrap_or_default();
                let why = [text(&v, "/result"), errors, text(&v, "/subtype")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
                self.result = Some(if bad { Err(format!("Claude Code reports: {why}")) } else { Ok(()) });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{Kind, Service};

    fn order(turns: Vec<Turn>, session: Option<(String, usize)>) -> Order {
        Order { service: Service { kind: Kind::Claude, model: "haiku".into(), ..Default::default() }, system: "s".into(), turns, session, folder: "x".into(), tools: vec![] }
    }

    #[test]
    fn it_gets_no_tools_but_ours_and_no_secret_on_the_command_line() {
        let a = arguments(&order(vec![], Some(("abc".into(), 0))), Path::new("s.md"), Path::new("t.json"));
        let a: Vec<_> = a.iter().map(|a| a.to_str().unwrap()).collect();
        let after = |f: &str| a[a.iter().position(|x| *x == f).unwrap() + 1];
        assert_eq!((after("--tools"), after("--setting-sources"), after("--allowedTools")), ("", "", "mcp__hexed__*"));
        assert_eq!((after("--model"), after("--resume"), after("--mcp-config")), ("haiku", "abc", "t.json"));
        assert!(a.contains(&"--strict-mcp-config") && !a.contains(&"--effort"));
        assert!(!a.iter().any(|a| a.contains("dangerously") || a.contains("bypass")));
    }

    #[test]
    fn it_is_told_only_what_it_does_not_know() {
        let said = |t: &str| Turn::Assistant { text: t.into(), calls: vec![], raw: None };
        let turns = vec![Turn::User("one".into()), said("two"), Turn::User("three".into())];
        assert_eq!(prompt(&order(turns.clone(), Some(("x".into(), 2)))), "three");
        let all = prompt(&order(turns, None));
        assert!(all.starts_with("<earlier_conversation>\nUser: one\n\nAssistant: two") && all.ends_with("\n\nthree"));
    }

    #[test]
    fn no_text_makes_it_read_a_file() {
        assert_eq!(plain("a @C:/x \"@y\" ?f@@YAXXZ me@home"), "a @\u{200B}C:/x \"@\u{200B}y\" ?f@@YAXXZ me@home");
        assert!(plain("@x").starts_with("@\u{200B}"));
    }

    #[test]
    fn what_it_prints_becomes_events() {
        let (mut r, mut all) = (Reading::default(), vec![]);
        for l in [
            r#"{"type":"system","subtype":"init","session_id":"s1","mcp_servers":[{"name":"hexed","status":"connected"}]}"#,
            r#"{"type":"stream_event","event":{"type":"message_start"}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"lo"}}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__hexed__state","input":{}}]}}"#,
            "warning: not json",
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello","total_cost_usd":0.01,"usage":{"input_tokens":3,"cache_read_input_tokens":4,"output_tokens":5}}"#,
        ] {
            r.line(l, &mut |e| all.push(e));
        }
        let text: String = all.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Hello", "not said twice");
        assert!(all.iter().any(|e| matches!(e, Event::Session(s) if s == "s1")));
        assert!(all.iter().any(|e| matches!(e, Event::Turn(Turn::Assistant { calls, .. }) if calls.first().is_some_and(|c| c.name == "state"))));
        assert!(all.iter().any(|e| matches!(e, Event::Usage(u) if (u.input, u.cached, u.output) == (7, 4, 5))));
        assert_eq!(r.result, Some(Ok(())));
        r.line(r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in"}"#, &mut |_| {});
        assert_eq!(r.result, Some(Err("Claude Code reports: Not logged in".into())));
    }
}
