//! A small MCP server through which Claude Code uses hexed's tools, while it answers one message.
//!
//! It listens on this computer only and wants to see a token that nobody else knows. What comes in is not
//! trusted: everything has a limit, and web pages are turned away.
use super::{Answer, Call, Out, TICK, tools::Tool};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const HEAD: u64 = 64 << 10;
const BODY: usize = 16 << 20;
/// Connections at a time.
const MOST: usize = 32;
/// Between two signs of life while a call waits, such as for a yes.
const ALIVE: Duration = Duration::from_secs(5);
/// Versions of the protocol whose tools are the same.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub struct Server {
    port: u16,
    out: Out,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    out: Out,
    token: String,
    port: u16,
    tools: Vec<&'static Tool>,
    open: AtomicUsize,
    calls: AtomicU32,
}

impl Server {
    pub(super) fn start(out: Out, token: String, tools: Vec<&'static Tool>) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared { out: out.clone(), token, port, tools, open: AtomicUsize::new(0), calls: AtomicU32::new(0) });
        let thread = std::thread::spawn(move || {
            for s in listener.incoming() {
                if shared.out.stop.is() {
                    break;
                }
                let Ok(s) = s else { continue };
                if shared.open.fetch_add(1, SeqCst) >= MOST {
                    shared.open.fetch_sub(1, SeqCst);
                    continue;
                }
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = shared.serve(&s);
                    // Closing on something that was not read yet would take the answer back.
                    let _ = s.shutdown(Shutdown::Write);
                    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
                    let _ = io::copy(&mut (&s).take(HEAD), &mut io::sink());
                    shared.open.fetch_sub(1, SeqCst);
                });
            }
        });
        Ok(Self { port, out, thread: Some(thread) })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.out.stop.now();
        // It waits for a connection, so that is what it gets.
        let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether two texts are the same, in a time that does not tell where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |n, (a, b)| n | (a ^ b)) == 0
}

fn respond(mut s: &TcpStream, status: &str, body: Option<&Value>) -> io::Result<()> {
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    s.flush()
}

impl Shared {
    fn serve(&self, s: &TcpStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        s.set_write_timeout(Some(Duration::from_secs(20)))?;
        s.set_nodelay(true)?;
        let mut r = BufReader::new(s);
        let mut head = r.by_ref().take(HEAD);
        let mut line = String::new();
        head.read_line(&mut line)?;
        let mut words = line.split_whitespace();
        let (method, path) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
        let (mut length, mut token, mut host, mut origin) = (None, String::new(), String::new(), false);
        loop {
            line.clear();
            if head.read_line(&mut line)? == 0 {
                return respond(s, "431 Request Header Fields Too Large", None);
            }
            let Some((name, value)) = line.trim_end().split_once(':') else { break };
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.parse::<usize>().ok(),
                "authorization" => token = value.strip_prefix("Bearer ").unwrap_or_default().into(),
                "host" => host = value.into(),
                "origin" => origin = true,
                _ => {}
            }
        }
        // A web page would tell where it is from, or come by another name.
        if origin || host != format!("127.0.0.1:{}", self.port) {
            return respond(s, "403 Forbidden", None);
        }
        if !same(&token, &self.token) {
            return respond(s, "401 Unauthorized", None);
        }
        if path != "/mcp" {
            return respond(s, "404 Not Found", None);
        }
        if method != "POST" {
            return respond(s, "405 Method Not Allowed", None);
        }
        let Some(length) = length else { return respond(s, "411 Length Required", None) };
        if length > BODY {
            return respond(s, "413 Content Too Large", None);
        }
        let mut body = vec![0; length];
        r.read_exact(&mut body)?;
        let Ok(v) = serde_json::from_slice::<Value>(&body) else {
            return respond(s, "400 Bad Request", Some(&json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "This is not JSON"}})));
        };
        // What has no number wants no answer.
        let Some(id) = v.get("id").filter(|i| i.is_string() || i.is_number()).cloned() else { return respond(s, "202 Accepted", None) };
        let params = v.get("params").cloned().unwrap_or_default();
        let result = match v.get("method").and_then(Value::as_str).unwrap_or_default() {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = VERSIONS.into_iter().find(|v| Some(*v) == asked).unwrap_or(VERSIONS[1]);
                json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "hexed", "version": env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            "tools/list" => {
                let looks = |t: &Tool| matches!(t.area, super::permit::Area::Look);
                json!({"tools": self.tools.iter().map(|t| json!({"name": t.name, "description": t.about, "inputSchema": t.schema(), "annotations": {"readOnlyHint": looks(t)}})).collect::<Vec<_>>()})
            }
            "tools/call" => return self.call(s, id, &params),
            m => {
                let e = json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("There is no {m} here")}});
                return respond(s, "200 OK", Some(&e));
            }
        };
        respond(s, "200 OK", Some(&json!({"jsonrpc": "2.0", "id": id, "result": result})))
    }

    /// A call can take as long as the user needs to say yes, so the answer is a stream that shows that
    /// somebody is still there. It is also how one notices that nobody waits any more.
    fn call(&self, mut s: &TcpStream, id: Value, params: &Value) -> io::Result<()> {
        write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n: called\n\n")?;
        s.flush()?;
        let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        let n = self.calls.fetch_add(1, SeqCst);
        let (reply, waiting) = super::Reply::new();
        self.out.say(super::Event::Call(Call { id: format!("mcp_{n}"), name: name.into(), args }, reply));
        let mut alive = Instant::now();
        let answer = loop {
            if self.out.stop.is() {
                break Answer::error("The user stopped this");
            }
            if let Some(a) = waiting.wait(TICK) {
                break a;
            }
            if alive.elapsed() > ALIVE {
                alive = Instant::now();
                write!(s, ": waiting\n\n")?;
                s.flush()?;
            }
        };
        let v = json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": answer.text}], "isError": answer.error}});
        write!(s, "event: message\ndata: {v}\n\n")?;
        s.flush()
    }
}
