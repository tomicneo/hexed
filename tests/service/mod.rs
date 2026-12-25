//! A service on this computer that answers with what a test has written down, as one with the Chat Completions
//! API does. So everything between it and the window is the real thing.
#![allow(dead_code, reason = "each file uses a part")]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Debug)]
pub enum Say {
    Text(&'static str),
    /// Calls of tools, and what it says before.
    Do(&'static str, Vec<(&'static str, Value)>),
    /// Begins to answer and does not come to an end.
    Hang(&'static str),
    Fail(u16, &'static str),
}

pub struct Service {
    pub url: String,
    /// The bodies of the requests.
    pub asked: Arc<Mutex<Vec<Value>>>,
}

impl Service {
    pub fn new(says: Vec<Say>) -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let list = asked.clone();
        std::thread::spawn(move || {
            for (n, s) in says.into_iter().enumerate() {
                let Ok((mut to, _)) = l.accept() else { return };
                list.lock().unwrap().push(body(&to));
                // One that hangs does not hold up the next.
                std::thread::spawn(move || answer(&mut to, n, s));
            }
        });
        Self { url, asked }
    }

    /// What the tools have answered, in the order of the calls, as the last request has it.
    pub fn results(&self) -> Vec<String> {
        let all = self.asked.lock().unwrap();
        let Some(m) = all.last().and_then(|b| b["messages"].as_array()) else { return vec![] };
        m.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap_or_default().to_string()).collect()
    }
    pub fn count(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

fn body(s: &TcpStream) -> Value {
    let mut r = BufReader::new(s);
    let mut n = 0;
    loop {
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        if let Some(v) = l.to_lowercase().strip_prefix("content-length: ") {
            n = v.trim().parse().unwrap();
        }
        if l.trim().is_empty() {
            break;
        }
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b).unwrap();
    serde_json::from_slice(&b).unwrap_or_default()
}

fn answer(to: &mut TcpStream, n: usize, s: Say) {
    let delta = |d: Value| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": d}]}));
    let words = |t: &str| t.split_inclusive(' ').map(|w| delta(json!({"content": w}))).collect::<String>();
    let end = |why: &str| format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", json!({"choices": [{"index": 0, "delta": {}, "finish_reason": why}]}), json!({"choices": [], "usage": {"prompt_tokens": 1200, "completion_tokens": 40}}));
    let hang = matches!(s, Say::Hang(_));
    let events = match s {
        Say::Fail(code, text) => {
            let b = json!({"error": {"message": text}}).to_string();
            let _ = write!(to, "HTTP/1.1 {code} No\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
            return;
        }
        Say::Text(t) => words(t) + &end("stop"),
        Say::Hang(t) => words(t),
        Say::Do(t, calls) => {
            let all: String = calls.iter().enumerate().map(|(i, (name, args))| delta(json!({"tool_calls": [{"index": i, "id": format!("call_{n}_{i}"), "type": "function", "function": {"name": name, "arguments": args.to_string()}}]}))).collect();
            words(t) + &all + &end("tool_calls")
        }
    };
    let _ = write!(to, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{events}");
    let _ = to.flush();
    if hang {
        std::thread::sleep(Duration::from_secs(20));
    }
}
