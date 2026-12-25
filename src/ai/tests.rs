//! Whole messages against a service of our own on this computer.
use super::{mcp::Server, *};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    time::Instant,
};

/// What the service was asked: the first line, the headers in lower case, and the body.
#[derive(Clone, Debug)]
struct Asked {
    line: String,
    head: String,
    body: Value,
}

/// Answers each request with the next of these.
struct Fake {
    url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

fn fake(answers: Vec<String>) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(vec![]));
    let list = asked.clone();
    std::thread::spawn(move || {
        for a in answers {
            let (mut s, _) = l.accept().unwrap();
            list.lock().unwrap().push(request(&s));
            // In small pieces, as a network has them.
            for c in a.as_bytes().chunks(7) {
                if s.write_all(c).is_err() {
                    break;
                }
            }
        }
    });
    Fake { url, asked }
}

fn request(s: &TcpStream) -> Asked {
    let mut r = BufReader::new(s);
    let (mut line, mut head) = (String::new(), String::new());
    r.read_line(&mut line).unwrap();
    loop {
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        if l.trim().is_empty() {
            break;
        }
        head += &l.to_lowercase();
    }
    let n = head.lines().find_map(|l| l.strip_prefix("content-length: ")?.trim().parse().ok()).unwrap_or(0);
    let mut body = vec![0; n];
    r.read_exact(&mut body).unwrap();
    Asked { line: line.trim().into(), head, body: serde_json::from_slice(&body).unwrap_or_default() }
}

fn answer(status: &str, kind: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn events(all: &[Value]) -> String {
    answer("200 OK", "text/event-stream", &(all.iter().map(|v| format!("data: {v}\n\n")).collect::<String>() + "data: [DONE]\n\n"))
}

fn delta(d: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": d}]})
}
fn finish(why: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": why}]})
}

fn order(kind: Kind, url: &str) -> Order {
    let service = Service { kind, url: url.into(), model: "m".into(), ..Default::default() };
    Order { service, system: "be brief".into(), turns: vec![Turn::User("hello".into())], session: None, folder: PathBuf::new(), tools: vec![tools::find("state").unwrap()] }
}

#[derive(Default, Debug)]
struct Told {
    text: String,
    thoughts: String,
    notes: Vec<String>,
    calls: Vec<Call>,
    turns: Vec<Turn>,
    usage: Usage,
    end: Option<Result<(), String>>,
}

/// Run it to its end, answering every call.
fn told(order: Order) -> Told {
    let run = Run::start(order, || {});
    let (mut t, start) = (Told::default(), Instant::now());
    while t.end.is_none() {
        assert!(start.elapsed() < Duration::from_secs(30), "{t:?}");
        match run.next() {
            None => std::thread::sleep(Duration::from_millis(2)),
            Some(Event::Text(x)) => t.text += &x,
            Some(Event::Thought(x)) => t.thoughts += &x,
            Some(Event::Note(x)) => t.notes.push(x),
            Some(Event::Call(c, r)) => {
                r.send(Answer::ok(format!("{} is fine", c.name)));
                t.calls.push(c);
            }
            Some(Event::Turn(x)) => push(&mut t.turns, x),
            Some(Event::Usage(u)) => t.usage += u,
            Some(Event::Session(_)) => {}
            Some(Event::Done(r)) => t.end = Some(r),
        }
    }
    t
}

#[test]
fn a_chat_with_a_call() {
    let f = fake(vec![
        events(&[
            delta(json!({"role": "assistant", "reasoning_content": "hm"})),
            delta(json!({"content": "Let me "})),
            delta(json!({"content": "look"})),
            delta(json!({"tool_calls": [{"index": 0, "id": "a", "function": {"name": "state", "arguments": ""}}]})),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "{\"x\""}}]})),
            delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": ":1}"}}]})),
            finish("tool_calls"),
            json!({"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 3, "prompt_tokens_details": {"cached_tokens": 4}}}),
        ]),
        events(&[delta(json!({"content": "Done"})), finish("stop")]),
    ]);
    let t = told(order(Kind::Chat, &f.url));
    assert_eq!((t.end, t.text.as_str(), t.thoughts.as_str()), (Some(Ok(())), "Let me lookDone", "hm"));
    assert_eq!(t.calls, [Call { id: "a".into(), name: "state".into(), args: json!({"x": 1}) }]);
    assert_eq!((t.usage.input, t.usage.cached, t.usage.output), (10, 4, 3));
    assert_eq!(t.turns.len(), 3);
    let asked = f.asked.lock().unwrap();
    assert_eq!(asked[0].line, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(asked[0].body["messages"], json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "hello"}]));
    assert_eq!(asked[0].body["tools"][0]["function"]["name"], "state");
    let m = &asked[1].body["messages"];
    assert_eq!((&m[2]["content"], &m[2]["tool_calls"][0]["function"]["arguments"], &m[2]["reasoning_content"]), (&json!("Let me look"), &json!("{\"x\":1}"), &json!("hm")));
    assert_eq!(m[3], json!({"role": "tool", "tool_call_id": "a", "content": "state is fine"}));
}

#[test]
fn responses_with_a_call() {
    let thought = json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "zzz", "summary": []});
    let call = json!({"type": "function_call", "id": "fc_1", "status": "completed", "call_id": "c1", "name": "state", "arguments": "{}"});
    let said = json!({"type": "message", "id": "m1", "role": "assistant", "content": [{"type": "output_text", "text": "Done"}]});
    let f = fake(vec![
        events(&[
            json!({"type": "response.created", "response": {"id": "r", "output": []}}),
            json!({"type": "response.reasoning_summary_text.delta", "delta": "hm"}),
            json!({"type": "response.output_item.done", "item": thought}),
            json!({"type": "response.output_item.done", "item": call}),
            json!({"type": "response.completed", "response": {"status": "completed", "output": [thought, call], "usage": {"input_tokens": 9, "output_tokens": 2}}}),
        ]),
        events(&[
            json!({"type": "response.output_text.delta", "delta": "Do"}),
            json!({"type": "response.output_text.delta", "delta": "ne"}),
            json!({"type": "response.output_item.done", "item": said}),
            json!({"type": "response.completed", "response": {"status": "completed", "output": [said]}}),
        ]),
    ]);
    let t = told(order(Kind::Responses, &format!("{}/v1/", f.url)));
    assert_eq!((t.end, t.text.as_str(), t.thoughts.as_str()), (Some(Ok(())), "Done", "hm"));
    let asked = f.asked.lock().unwrap();
    assert_eq!(asked[0].line, "POST /v1/responses HTTP/1.1");
    assert_eq!((&asked[0].body["store"], &asked[0].body["instructions"]), (&json!(false), &json!("be brief")));
    let want = json!([
        {"role": "user", "content": "hello"},
        {"type": "reasoning", "encrypted_content": "zzz", "summary": []},
        {"type": "function_call", "call_id": "c1", "name": "state", "arguments": "{}"},
        {"type": "function_call_output", "call_id": "c1", "output": "state is fine"},
    ]);
    assert_eq!(asked[1].body["input"], want);
}

#[test]
fn services_that_do_it_differently() {
    // All at once, a call without a number whose arguments are an object, and thoughts in the text.
    let whole = json!({"choices": [{"finish_reason": "tool_calls", "message": {"content": "<think>\nwell</think>\n\nOne", "tool_calls": [{"function": {"name": "state", "arguments": {"a": 1}}}, {"function": {"name": "state", "arguments": "{oops"}}]}}]});
    let f = fake(vec![
        // One that does not know a field that nobody needs.
        answer("400 Bad Request", "application/json", r#"{"error": {"message": "Unknown field: stream_options"}}"#),
        answer("200 OK", "application/json", &whole.to_string()),
        // Every call is the first one.
        events(&[
            delta(json!({"content": "<thi"})),
            delta(json!({"content": "nk>a"})),
            delta(json!({"content": "b</thin"})),
            delta(json!({"content": "k>c"})),
            delta(json!({"tool_calls": [{"index": 0, "id": "x", "function": {"name": "state", "arguments": "{}"}, "extra_content": {"google": {"thought_signature": "s"}}}]})),
            delta(json!({"tool_calls": [{"index": 0, "id": "y", "function": {"name": "state", "arguments": "{}"}}]})),
            finish("tool_calls"),
        ]),
        events(&[delta(json!({"content": "<b> is no thought"})), finish("length")]),
    ]);
    let t = told(order(Kind::Chat, &f.url));
    assert_eq!((t.end, t.text.as_str(), t.thoughts.as_str()), (Some(Ok(())), "Onec<b> is no thought", "wellab"));
    assert_eq!(t.calls.iter().map(|c| c.args.clone()).collect::<Vec<_>>(), [json!({"a": 1}), json!("{oops"), json!({}), json!({})]);
    assert!(t.notes[0].contains("cut off"), "{:?}", t.notes);
    let asked = f.asked.lock().unwrap();
    assert!(asked[0].body.get("stream_options").is_some() && asked[1..].iter().all(|a| a.body.get("stream_options").is_none()));
    let calls = &asked[3].body["messages"][5]["tool_calls"];
    assert_eq!((&calls[0]["extra_content"]["google"]["thought_signature"], calls[1].get("extra_content")), (&json!("s"), None));
}

#[test]
fn what_goes_wrong_is_said_in_words() {
    let end = |answers: Vec<String>| told(order(Kind::Chat, &fake(answers).url));
    let t = end(vec![answer("401 Unauthorized", "application/json", r#"{"error": {"message": "Incorrect API key"}}"#)]);
    assert_eq!(t.end, Some(Err("The service does not accept the key: Incorrect API key".into())));
    let t = end(vec![answer("302 Found\r\nLocation: http://127.0.0.1:1/x", "text/html", "")]);
    assert!(t.end.unwrap().unwrap_err().contains("another address"));
    let t = end(vec![events(&[delta(json!({"content": "half"})), json!({"error": {"message": "overloaded"}})])]);
    assert_eq!((t.text.as_str(), t.end), ("half", Some(Err("The service reports an error: overloaded".into()))));
    // It breaks off before all that was promised has come.
    let t = end(vec!["HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 900\r\n\r\ndata: {}\n\n".into()]);
    assert!(t.end.unwrap().is_err());
    // A moment later it works.
    let t = end(vec![answer("429 Too Many Requests\r\nRetry-After: 1", "application/json", "{}"), events(&[delta(json!({"content": "ok"})), finish("stop")])]);
    assert_eq!((t.text.as_str(), t.end, t.notes.len()), ("ok", Some(Ok(())), 1));
    let t = told(order(Kind::Chat, "http://127.0.0.1:1"));
    assert!(t.end.unwrap().unwrap_err().contains("cannot be reached"));
}

#[test]
fn the_key_goes_into_its_header_and_nowhere_else() {
    let f = fake(vec![answer("200 OK", "application/json", r#"{"data": [{"id": "b"}, {"id": "a"}]}"#), events(&[finish("stop")])]);
    let mut o = order(Kind::Chat, &f.url);
    // Any variable will do. This one is always there.
    o.service.key = Secret::new("$PATH").unwrap();
    o.service.extra = r#"{"temperature": 0, "stream_options": null}"#.into();
    let path = std::env::var("PATH").unwrap().trim().to_lowercase();
    if path.is_ascii() {
        assert_eq!(models(&o.service, &Stop::default()).unwrap(), ["a", "b"]);
        told(o);
        let asked = f.asked.lock().unwrap();
        assert_eq!(asked[0].line, "GET /v1/models HTTP/1.1");
        assert!(asked.iter().all(|a| a.head.contains(&format!("authorization: bearer {path}")) && !a.line.to_lowercase().contains(&path) && !a.body.to_string().to_lowercase().contains(&path)));
        assert_eq!((asked[1].body.get("temperature"), asked[1].body.get("stream_options")), (Some(&json!(0)), None));
    }
}

#[test]
fn stopping_does_not_wait_for_the_network() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let run = Run::start(order(Kind::Chat, &format!("http://{}", l.local_addr().unwrap())), || {});
    let _s = l.accept().unwrap();
    let start = Instant::now();
    run.stop.now();
    while !matches!(run.next(), Some(Event::Done(_))) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn addresses_as_people_paste_them() {
    let at = |url: &str| Service { url: url.into(), ..Default::default() }.address("responses");
    for (url, want) in [
        ("http://localhost:11434", "http://localhost:11434/v1/responses"),
        (" https://api.openai.com/v1/ ", "https://api.openai.com/v1/responses"),
        ("https://a.b/api/v1/chat/completions", "https://a.b/api/v1/responses"),
        ("https://x.azure.com/openai/v1?api-version=preview", "https://x.azure.com/openai/v1/responses?api-version=preview"),
        ("https://h/openai/deployments/d/chat/completions?api-version=1", "https://h/openai/deployments/d/responses?api-version=1"),
    ] {
        assert_eq!(at(url).unwrap(), want);
    }
    assert!(at("api.openai.com").is_err() && at("https://").is_err() && at("file:///c:/x").is_err());
    let bare = |url: &str| Service { url: url.into(), ..Default::default() }.is_bare();
    assert!(bare("http://192.168.0.7:8000/v1") && bare("http://localhost.evil.com") && bare("http://localhost@evil.com"));
    assert!(!bare("http://localhost:1") && !bare("http://127.0.0.1/v1") && !bare("http://[::1]:80") && !bare("https://a.b"));
}

#[test]
fn a_long_conversation_is_made_to_fit() {
    let call = |n: u32| Turn::Assistant { text: "x".repeat(100), calls: vec![Call::new(n.to_string(), "state", "")], raw: None };
    let mut turns = vec![Turn::User("first".into())];
    for n in 0..20 {
        turns.extend([call(n), Turn::Results(vec![(n.to_string(), Answer::ok("y".repeat(1000)))])]);
    }
    let whole = turns.clone();
    agent::fit(&mut turns, 1 << 20);
    assert_eq!(turns, whole);
    agent::fit(&mut turns, 12_000);
    assert_eq!(turns.len(), whole.len(), "only results are gone");
    assert_eq!(turns.last(), whole.last());
    assert!(matches!(&turns[2], Turn::Results(r) if r[0].1.text.contains("Left out")));
    turns.push(Turn::User("second".into()));
    agent::fit(&mut turns, 1000);
    assert_eq!(turns, [Turn::User("second".into())]);
    // Every call has a result, and each belongs to its call.
    let mut broken = vec![call(1), Turn::User("stop".into()), call(2)];
    mend(&mut broken, &[]);
    assert_eq!(broken.len(), 5);
    assert!(matches!((&broken[1], &broken[4]), (Turn::Results(a), Turn::Results(b)) if a[0].0 == "1" && b[0].0 == "2"));
}

/// Speak to our server as Claude Code does.
fn post(url: &str, head: &str, body: &str) -> (String, String) {
    let host = url.strip_prefix("http://").unwrap().split('/').next().unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n{head}\r\n{body}", body.len()).unwrap();
    let mut all = String::new();
    let _ = s.read_to_string(&mut all);
    let (head, body) = all.split_once("\r\n\r\n").unwrap_or_default();
    (head.lines().next().unwrap_or_default().into(), body.into())
}

#[test]
fn tools_are_offered_only_to_who_knows_the_token() {
    let (tx, rx) = mpsc::channel();
    let out = Out { tx, wake: Arc::new(|| {}), stop: Stop::default() };
    let server = Server::start(out, "t0ken".into(), tools::ALL.iter().collect()).unwrap();
    let url = server.url();
    let ask = |method: &str, params: Value| json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}).to_string();
    let ping = ask("ping", json!({}));
    let good = "Authorization: Bearer t0ken\r\n";
    assert!(post(&url, "", &ping).0.contains("401"));
    assert!(post(&url, "Authorization: Bearer t0kem\r\n", &ping).0.contains("401"));
    assert!(post(&url, &format!("{good}Origin: https://evil.com\r\n"), &ping).0.contains("403"));
    assert!(post(&url.replace("127.0.0.1", "localhost"), good, &ping).0.contains("403"), "by another name");
    assert!(post(&url, good, "{").0.contains("400"));
    assert!(post(&url, good, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string()).0.contains("202"));
    let result = |body: &str| serde_json::from_str::<Value>(body).unwrap()["result"].clone();
    assert_eq!(result(&post(&url, good, &ask("initialize", json!({"protocolVersion": "2025-03-26"}))).1)["protocolVersion"], "2025-03-26");
    assert_eq!(result(&post(&url, good, &ask("tools/list", json!({}))).1)["tools"].as_array().unwrap().len(), tools::ALL.len());

    let call = ask("tools/call", json!({"name": "state", "arguments": {}}));
    let waits = std::thread::spawn({
        let (url, call) = (url.clone(), call.clone());
        move || post(&url, good, &call).1
    });
    let Event::Call(c, reply) = rx.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!() };
    assert_eq!(c.name, "state");
    reply.send(Answer::error("no"));
    let body = waits.join().unwrap();
    let data = body.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
    assert_eq!(result(data), json!({"content": [{"type": "text", "text": "no"}], "isError": true}));
    // One that waits is let go when it is over.
    let waits = std::thread::spawn(move || post(&url, good, &call).1);
    let Event::Call(_, reply) = rx.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!() };
    drop(server);
    waits.join().unwrap();
    let start = Instant::now();
    while !reply.is_gone() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
}
