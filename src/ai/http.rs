//! Requests to a service. Reading happens on a thread of its own, so stopping never waits for the network.
use super::{Event, Out, Service, Stop, TICK, sse::Events};
use serde_json::Value;
use std::{
    io::Read,
    sync::mpsc::{self, RecvTimeoutError, SyncSender},
    time::Duration,
};

/// A model that thinks says nothing for minutes.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// How much is read of an answer that is no stream.
const WHOLE: u64 = 32 << 20;
/// Attempts after the first one.
const AGAIN: u32 = 3;

/// Why there was no answer.
pub struct Failure {
    pub status: u16,
    pub text: String,
    wait: Option<u64>,
}

impl Failure {
    pub fn new(text: impl Into<String>) -> Self {
        Self { status: 0, text: text.into(), wait: None }
    }
    /// It may well work in a moment.
    fn passes(&self) -> bool {
        matches!(self.status, 408 | 429 | 500 | 502 | 503 | 504 | 529)
    }
}

enum News {
    /// Events follow, or else one piece of JSON.
    Begins { events: bool },
    Bytes(Vec<u8>),
    End(Result<(), Failure>),
}

fn agent(url: &str) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder();
    // Nobody else has to see what stays on this computer.
    let config = if super::is_here(url) { config.proxy(None) } else { config };
    config
        .tls_config(tls)
        .http_status_as_error(false)
        // What is asked and the key belong to nobody but the address the user gave.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent("hexed")
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(PATIENCE))
        .timeout_per_read(Some(PATIENCE))
        .build()
        .into()
}

/// Send `body`, or without one ask for what is there, and hand on what comes back.
fn send(url: String, key: Option<String>, body: Option<String>) -> mpsc::Receiver<News> {
    let (tx, rx) = mpsc::sync_channel(64);
    std::thread::spawn(move || {
        let end = receive(&url, key, body, &tx);
        let _ = tx.send(News::End(end));
    });
    rx
}

fn receive(url: &str, key: Option<String>, body: Option<String>, tx: &SyncSender<News>) -> Result<(), Failure> {
    let agent = agent(url);
    let key = key.map(|k| format!("Bearer {k}"));
    let sent = match body {
        Some(b) => {
            let r = agent.post(url).header("content-type", "application/json").header("accept", "text/event-stream, application/json");
            if let Some(k) = &key { r.header("authorization", k) } else { r }.send(b)
        }
        None => {
            let r = agent.get(url).header("accept", "application/json");
            if let Some(k) = &key { r.header("authorization", k) } else { r }.call()
        }
    };
    let mut r = sent.map_err(|e| Failure::new(plain(e)))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        let wait = r.headers().get("retry-after").and_then(|v| v.to_str().ok()?.trim().parse().ok());
        let mut text = vec![];
        let _ = r.body_mut().as_reader().take(1 << 16).read_to_end(&mut text);
        return Err(Failure { status, text: refused(status, &String::from_utf8_lossy(&text)), wait });
    }
    let events = r.body().mime_type().is_some_and(|m| m.eq_ignore_ascii_case("text/event-stream"));
    let _ = tx.send(News::Begins { events });
    let mut body = r.body_mut().as_reader();
    let mut buf = vec![0; 1 << 14];
    loop {
        let n = body.read(&mut buf).map_err(|e| Failure::new(if e.kind() == std::io::ErrorKind::TimedOut { "The service stopped answering" } else { "The connection broke off in the middle of the answer" }))?;
        // Nobody listening means it was stopped.
        if n == 0 || tx.send(News::Bytes(buf[..n].to_vec())).is_err() {
            return Ok(());
        }
    }
}

/// What a service says is wrong, in its words.
pub fn complaint(v: &Value) -> Option<String> {
    let e = v.get("error").filter(|e| !e.is_null()).unwrap_or(v);
    let text = [e.get("message"), e.get("detail"), Some(e)].into_iter().flatten().find_map(Value::as_str)?;
    Some(short(text))
}

fn short(text: &str) -> String {
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 400 { text.chars().take(400).chain("…".chars()).collect() } else { text }
}

fn refused(status: u16, body: &str) -> String {
    // Google wraps it into a list.
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let said = complaint(v.get(0).unwrap_or(&v)).or_else(|| Some(short(body)).filter(|b| !b.is_empty() && !b.starts_with('<')));
    let said = said.map_or(String::new(), |s| format!(": {s}"));
    match status {
        401 | 403 => format!("The service does not accept the key{said}"),
        402 => format!("The service wants to be paid first{said}"),
        404 => format!("The service does not know this address or model{said}"),
        413 => format!("This is more than the service takes at once{said}"),
        429 => format!("The service asks to slow down{said}"),
        300..=399 => "The service sends us to another address. Put that one into the preferences".into(),
        _ => format!("The service answered with error {status}{said}"),
    }
}

fn plain(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "The service did not answer in time",
        ureq::Error::HostNotFound => "The service cannot be found. Is this computer online?",
        ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "The service cannot be reached. Is it running?",
        ureq::Error::BadUri(_) => "The address of the service is not a valid one",
        ureq::Error::NativeTls(_) => "No secure connection to the service could be made",
        _ => "The service gave an answer that makes no sense",
    }
    .into()
}

const STOPPED: &str = "Stopped";

pub fn get(service: &Service, function: &str, stop: &Stop) -> Result<Value, String> {
    let rx = send(service.address(function)?, service.key.open()?, None);
    let mut all = vec![];
    loop {
        match rx.recv_timeout(TICK) {
            _ if stop.is() => return Err(STOPPED.into()),
            Ok(News::Begins { .. }) => {}
            Ok(News::Bytes(b)) if all.len() as u64 + b.len() as u64 <= WHOLE => all.extend(b),
            Ok(News::Bytes(_)) => return Err("The service sent far more than an answer can hold".into()),
            Ok(News::End(end)) => {
                end.map_err(|f| f.text)?;
                return serde_json::from_slice(&all).map_err(|_| "The service gave an answer that makes no sense".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("The connection broke off".into()),
        }
    }
}

/// What comes back from a question.
pub enum Piece<'a> {
    /// One event of a stream.
    Part(&'a Value),
    /// All at once, from a service that does not stream.
    Whole(&'a Value),
}

/// Ask, and hand on each piece as it comes. `each` says what is wrong if that is what a piece is about.
/// Whether the stream was ended as it should be is for the caller to see. What fails for a moment is tried
/// again, unless something came already.
pub fn stream(service: &Service, function: &str, body: &Value, out: &Out, each: &mut dyn FnMut(Piece) -> Result<(), String>) -> Result<(), Failure> {
    let url = service.address(function).map_err(Failure::new)?;
    let key = service.key.open().map_err(Failure::new)?;
    let body = body.to_string();
    let mut tries = 0;
    loop {
        let mut began = false;
        match once(send(url.clone(), key.clone(), Some(body.clone())), &out.stop, &mut began, each) {
            Err(f) if f.passes() && !began && tries < AGAIN && !out.stop.is() => {
                tries += 1;
                let wait = f.wait.unwrap_or(1 << tries).clamp(1, 60);
                out.say(Event::Note(format!("{}. Trying again in {wait} s", f.text)));
                out.stop.sleep(Duration::from_secs(wait));
            }
            r => return r,
        }
    }
}

fn once(rx: mpsc::Receiver<News>, stop: &Stop, began: &mut bool, each: &mut dyn FnMut(Piece) -> Result<(), String>) -> Result<(), Failure> {
    let (mut events, mut whole, mut as_events) = (Events::default(), vec![], true);
    let mut wrong = Ok(());
    let mut one = |data: &str, wrong: &mut Result<(), String>| {
        if wrong.is_ok()
            && data.trim() != "[DONE]"
            && let Ok(v) = serde_json::from_str::<Value>(data)
        {
            *wrong = each(Piece::Part(&v));
        }
    };
    loop {
        match rx.recv_timeout(TICK) {
            _ if stop.is() => return Err(Failure::new(STOPPED)),
            Ok(News::Begins { events }) => (as_events, *began) = (events, true),
            Ok(News::Bytes(b)) if as_events => events.feed(&b, &mut |d| one(d, &mut wrong)).map_err(Failure::new)?,
            Ok(News::Bytes(b)) if whole.len() as u64 + b.len() as u64 <= WHOLE => whole.extend(b),
            Ok(News::Bytes(_)) => return Err(Failure::new("The service sent far more than an answer can hold")),
            Ok(News::End(end)) => {
                end?;
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(Failure::new("The connection broke off")),
        }
        if let Err(e) = wrong {
            return Err(Failure::new(e));
        }
    }
    if as_events {
        events.end(&mut |d| one(d, &mut wrong));
    } else if let Ok(v) = serde_json::from_slice::<Value>(&whole) {
        wrong = each(Piece::Whole(&v));
    } else {
        // Events that are not called that.
        events.feed(&whole, &mut |d| one(d, &mut wrong)).map_err(Failure::new)?;
        events.end(&mut |d| one(d, &mut wrong));
    }
    wrong.map_err(Failure::new)
}
