//! The assistant's side of the wire: the services that answer, the conversation, and the rules for what the
//! assistant may do. Knows nothing about the window.
//!
//! A message runs on a thread of its own and says what happens as [`Event`]s. Tools belong to whoever reads
//! those: a call comes with a [`Reply`], and the thread waits until that is used.
mod agent;
mod chat;
pub mod claude;
mod http;
pub mod mcp;
pub mod permit;
mod responses;
pub mod secret;
mod sse;
#[cfg(test)]
mod tests;
pub mod tools;

use secret::Secret;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::Duration,
};

/// How a service is spoken to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Kind {
    /// `POST /chat/completions`, which nearly everything understands.
    #[default]
    Chat,
    /// `POST /responses`.
    Responses,
    /// Claude Code without its window, with the account it is signed in to.
    Claude,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Responses, Kind::Chat, Kind::Claude];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Chat => "Chat Completions",
            Kind::Responses => "Responses",
            Kind::Claude => "Claude Code",
        }
    }
}

/// Somebody who answers.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub name: String,
    pub kind: Kind,
    /// Up to and with `/v1`. For Claude Code the program, empty to look for it.
    pub url: String,
    pub key: Secret,
    pub model: String,
    /// How hard it thinks, in the service's own word. Empty leaves that to the service.
    pub effort: String,
    /// How much of a conversation it can take, in thousands of tokens.
    pub room: u32,
    /// JSON that is added to every request. `null` takes a field out.
    pub extra: String,
}

impl Default for Service {
    fn default() -> Self {
        Self { name: String::new(), kind: Kind::Chat, url: String::new(), key: Secret::default(), model: String::new(), effort: String::new(), room: 100, extra: String::new() }
    }
}

impl Service {
    /// Those that can be added with one click. The last one is for everything else.
    pub fn presets() -> Vec<Service> {
        let one = |name: &str, kind, url: &str, room| Service { name: name.into(), kind, url: url.into(), room, ..Default::default() };
        vec![
            one("OpenAI", Kind::Responses, "https://api.openai.com/v1", 200),
            one("Claude Code", Kind::Claude, "", 200),
            one("OpenRouter", Kind::Chat, "https://openrouter.ai/api/v1", 100),
            one("Ollama", Kind::Chat, "http://localhost:11434/v1", 32),
            one("LM Studio", Kind::Chat, "http://localhost:1234/v1", 32),
            one("Other", Kind::Chat, "", 100),
        ]
    }

    /// What is missing before it can be asked something.
    pub fn lacks(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Claude => None,
            _ if self.url.trim().is_empty() => Some("It needs an address"),
            _ if self.model.trim().is_empty() => Some("It needs a model"),
            _ => None,
        }
    }

    /// The address of one of its functions. People paste all kinds of addresses, from the bare host to a
    /// whole function.
    pub fn address(&self, function: &str) -> Result<String, String> {
        let url = self.url.trim().trim_end_matches('/');
        // Some need a version in the question, such as `?api-version=preview`.
        let (url, question) = url.split_once('?').map_or((url, None), |(u, q)| (u.trim_end_matches('/'), Some(q)));
        let url = ["/chat/completions", "/responses", "/models"].iter().find_map(|e| url.strip_suffix(e)).unwrap_or(url).trim_end_matches('/');
        let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or("The address of the service must start with https:// or http://")?;
        if rest.is_empty() || rest.starts_with('/') || rest.contains(char::is_whitespace) {
            return Err("The address of the service is not a valid one".into());
        }
        let version = if rest.contains('/') { "" } else { "/v1" };
        Ok(format!("{url}{version}/{function}{}", question.map_or(String::new(), |q| format!("?{q}"))))
    }

    /// Whether a key and everything else goes to another computer where anyone on the way can read it.
    pub fn is_bare(&self) -> bool {
        self.kind != Kind::Claude && self.url.trim().starts_with("http://") && !is_here(self.url.trim())
    }

    /// Tells whose words `Raw` are.
    fn mark(&self) -> String {
        format!("{:?} {} {}", self.kind, self.url.trim(), self.model.trim())
    }
}

/// Something the assistant wants done.
#[derive(Clone, PartialEq, Debug)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// An object, or the text itself if it was no JSON.
    pub args: Value,
}

impl Call {
    fn new(id: impl Into<String>, name: impl Into<String>, args: &str) -> Self {
        let args = if args.trim().is_empty() { Value::Object(Default::default()) } else { serde_json::from_str(args).unwrap_or_else(|_| Value::String(args.into())) };
        Self { id: id.into(), name: name.into(), args }
    }
    /// The arguments as the services want them back. Some refuse a conversation with broken ones in it.
    fn args(&self) -> String {
        if self.args.is_object() { self.args.to_string() } else { "{}".into() }
    }
}

/// What came of a call.
#[derive(Clone, PartialEq, Debug)]
pub struct Answer {
    pub text: String,
    pub error: bool,
}

impl Answer {
    pub fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: false }
    }
    pub fn error(text: impl Into<String>) -> Self {
        Self { text: text.into(), error: true }
    }
}

/// What a service said in its own form, with things in it that only the service understands.
#[derive(Clone, PartialEq, Debug)]
pub struct Raw {
    by: String,
    items: Vec<Value>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Turn {
    User(String),
    Assistant { text: String, calls: Vec<Call>, raw: Option<Raw> },
    /// By the id of the call.
    Results(Vec<(String, Answer)>),
}

/// Tokens, as far as the service says.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// In dollars.
    pub cost: f64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, o: Self) {
        self.input += o.input;
        self.cached += o.cached;
        self.output += o.output;
        self.cost += o.cost;
    }
}

#[derive(Debug)]
pub enum Event {
    /// More of the answer.
    Text(String),
    /// More of what it thinks aloud.
    Thought(String),
    Call(Call, Reply),
    /// Belongs to the conversation from now on.
    Turn(Turn),
    Usage(Usage),
    /// Something to know that is no failure, such as another attempt.
    Note(String),
    /// Under this name Claude Code goes on with the conversation.
    Session(String),
    /// The last one.
    Done(Result<(), String>),
}

/// Takes the answer to a call to whoever waits for it.
#[derive(Clone, Debug)]
pub struct Reply {
    tx: Sender<Answer>,
    gone: Arc<AtomicBool>,
}

/// The end that waits.
struct Waiting {
    rx: Receiver<Answer>,
    gone: Arc<AtomicBool>,
}

impl Reply {
    fn new() -> (Reply, Waiting) {
        let (tx, rx) = mpsc::channel();
        let gone = Arc::new(AtomicBool::new(false));
        (Reply { tx, gone: gone.clone() }, Waiting { rx, gone })
    }
    pub fn send(&self, answer: Answer) {
        let _ = self.tx.send(answer);
    }
    /// Nobody waits any more, so nothing should be done for it.
    pub fn is_gone(&self) -> bool {
        self.gone.load(SeqCst)
    }
}

impl Waiting {
    /// `None`: not yet.
    fn wait(&self, time: Duration) -> Option<Answer> {
        match self.rx.recv_timeout(time) {
            Ok(a) => Some(a),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Answer::error("hexed could not carry this out")),
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.gone.store(true, SeqCst);
    }
}

/// Set once, for good.
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn now(&self) {
        self.0.store(true, SeqCst);
    }
    pub fn is(&self) -> bool {
        self.0.load(SeqCst)
    }
    /// Sleep, unless it is time to stop.
    fn sleep(&self, time: Duration) {
        let until = std::time::Instant::now() + time;
        while !self.is() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// How often whoever waits looks whether to stop.
const TICK: Duration = Duration::from_millis(50);

/// Where a running message puts its events.
#[derive(Clone)]
struct Out {
    tx: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    stop: Stop,
}

impl Out {
    fn say(&self, e: Event) {
        // Nobody listens any more.
        if self.tx.send(e).is_err() {
            self.stop.now();
        }
        (self.wake)();
    }

    /// Have a call carried out. `None`: it is time to stop.
    fn ask(&self, call: Call) -> Option<Answer> {
        let (reply, waiting) = Reply::new();
        self.say(Event::Call(call, reply));
        while !self.stop.is() {
            if let Some(a) = waiting.wait(TICK) {
                return Some(a);
            }
        }
        None
    }
}

/// Whether an address is one of this computer.
fn is_here(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |u| u.1);
    let host = rest.split(['/', '?']).next().unwrap_or_default().rsplit('@').next().unwrap_or_default();
    let host = host.strip_prefix('[').and_then(|h| h.split(']').next()).unwrap_or_else(|| host.split(':').next().unwrap_or_default());
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

/// Everything needed to answer one message, which is the last turn.
#[derive(Clone)]
pub struct Order {
    pub service: Service,
    /// What the assistant is told about itself and hexed.
    pub system: String,
    pub turns: Vec<Turn>,
    /// Where Claude Code left off, and how many of `turns` it knows.
    pub session: Option<(String, usize)>,
    /// Where Claude Code runs. It keeps its conversations by folder.
    pub folder: PathBuf,
    /// The tools that are offered.
    pub tools: Vec<&'static tools::Tool>,
}

/// A message being answered. Dropping it stops that.
pub struct Run {
    rx: Receiver<Event>,
    stop: Stop,
}

impl Run {
    pub fn start(order: Order, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Stop::default();
        let out = Out { tx, wake: Arc::new(wake), stop: stop.clone() };
        std::thread::spawn(move || {
            // A panic must not leave the window waiting for the end.
            let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match order.service.kind {
                Kind::Claude => claude::run(order, &out),
                _ => agent::run(order, &out),
            }));
            out.say(Event::Done(said.unwrap_or_else(|_| Err("Something went wrong here".into()))));
        });
        Self { rx, stop }
    }

    pub fn next(&self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(e) => Some(e),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Event::Done(Err("Something went wrong here".into()))),
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.now();
    }
}

/// The models a service has, by name.
pub fn models(service: &Service, stop: &Stop) -> Result<Vec<String>, String> {
    if service.kind == Kind::Claude {
        return Ok(["fable", "opus", "sonnet", "haiku"].map(String::from).to_vec());
    }
    let v = http::get(service, "models", stop)?;
    let all = v.get("data").or_else(|| v.get("models")).and_then(Value::as_array).ok_or("The service does not say which models it has")?;
    let name = |m: &Value| m.get("id").or_else(|| m.get("name")).and_then(Value::as_str).map(String::from);
    let mut all: Vec<String> = all.iter().filter_map(name).collect();
    all.sort();
    all.dedup();
    Ok(all)
}

/// Add to a conversation. What Claude Code says comes in many small parts, which belong together.
pub fn push(turns: &mut Vec<Turn>, new: Turn) {
    match (turns.last_mut(), new) {
        (Some(Turn::Results(all)), Turn::Results(more)) => all.extend(more),
        (Some(Turn::Assistant { text, calls, raw: None }), Turn::Assistant { text: t, calls: c, raw: None }) => {
            if !text.is_empty() && !t.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&t);
            calls.extend(c);
        }
        (_, new) => turns.push(new),
    }
}

/// Answers for calls that have none: every service insists on one for each. `done` are those that are known
/// though the service was not told any more.
pub fn mend(turns: &mut Vec<Turn>, done: &[(Call, Answer)]) {
    let mut i = 0;
    while i < turns.len() {
        if let Turn::Assistant { calls, .. } = &turns[i]
            && !calls.is_empty()
        {
            let calls = calls.clone();
            if !matches!(turns.get(i + 1), Some(Turn::Results(_))) {
                turns.insert(i + 1, Turn::Results(vec![]));
            }
            if let Turn::Results(all) = &mut turns[i + 1] {
                // Claude Code numbers its calls in another way than those that reach hexed.
                let known = |c: &Call| done.iter().rev().find(|d| d.0.id == c.id).or_else(|| done.iter().rev().find(|d| d.0.name == c.name && d.0.args == c.args)).map(|d| d.1.clone());
                let missing = calls.into_iter().filter(|c| !all.iter().any(|r| r.0 == c.id)).collect::<Vec<_>>();
                all.extend(missing.into_iter().map(|c| (c.id.clone(), known(&c).unwrap_or_else(|| Answer::error("The user stopped this before it was carried out")))));
            }
        }
        i += 1;
    }
}
