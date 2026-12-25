//! Chat Completions, as OpenAI made it and dozens of others copied it, each a little differently.
use super::{Answer, Call, Event, Order, Raw, Turn, Usage, http, tools::Tool};
use serde_json::{Map, Value, json};

/// What is asked, with what this very service said before in its own form.
pub fn body(order: &Order, turns: &[Turn]) -> Value {
    let s = &order.service;
    let mut messages = vec![json!({"role": "system", "content": order.system})];
    for t in turns {
        match t {
            Turn::User(text) => messages.push(json!({"role": "user", "content": text})),
            Turn::Assistant { text, calls, raw } => {
                let mut m = Map::new();
                m.insert("role".into(), "assistant".into());
                m.insert("content".into(), if text.is_empty() && !calls.is_empty() { Value::Null } else { text.as_str().into() });
                let own = raw.as_ref().filter(|r| r.by == s.mark()).and_then(|r| r.items.first());
                if !calls.is_empty() {
                    let extra = |c: &Call| own?.get("calls")?.get(&c.id).cloned();
                    let one = |c: &Call| {
                        let mut v = json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args()}});
                        if let Some(e) = extra(c) {
                            v["extra_content"] = e;
                        }
                        v
                    };
                    m.insert("tool_calls".into(), calls.iter().map(one).collect());
                }
                if let Some(Value::Object(fields)) = own.and_then(|o| o.get("fields")) {
                    m.extend(fields.clone());
                }
                messages.push(m.into());
            }
            Turn::Results(all) => messages.extend(all.iter().map(|(id, a)| json!({"role": "tool", "tool_call_id": id, "content": said(a)}))),
        }
    }
    let mut body = json!({"model": s.model.trim(), "messages": messages, "stream": true, "stream_options": {"include_usage": true}});
    if !order.tools.is_empty() {
        let one = |t: &&Tool| json!({"type": "function", "function": {"name": t.name, "description": t.about, "parameters": t.schema()}});
        body["tools"] = order.tools.iter().map(one).collect();
    }
    if !s.effort.is_empty() {
        body["reasoning_effort"] = s.effort.as_str().into();
    }
    body
}

/// Neither service has a place for whether a call failed.
pub(super) fn said(a: &Answer) -> String {
    if a.error { format!("Error: {}", a.text) } else { a.text.clone() }
}

#[derive(Default)]
struct Part {
    index: Option<u64>,
    id: String,
    name: String,
    args: String,
    /// What Google wants back.
    extra: Option<Value>,
}

/// An answer, put together from its pieces.
#[derive(Default)]
pub struct Reading {
    text: String,
    calls: Vec<Part>,
    /// Thoughts that have to be sent back, by the name of their field.
    fields: Map<String, Value>,
    thinking: Thinking,
    usage: Option<Usage>,
    finish: Option<String>,
}

/// Models that run at home often write what they think into the answer, between `<think>` and `</think>`.
#[derive(Default)]
struct Thinking {
    held: String,
    state: State,
}

#[derive(Default, PartialEq, Clone, Copy)]
enum State {
    #[default]
    Start,
    Inside,
    Outside,
}

impl Thinking {
    fn feed(&mut self, more: &str, each: &mut dyn FnMut(bool, &str)) {
        const TAGS: [&str; 2] = ["<think>", "</think>"];
        self.held.push_str(more);
        if self.state == State::Start {
            let t = self.held.trim_start();
            if let Some(rest) = t.strip_prefix(TAGS[0]) {
                (self.held, self.state) = (rest.trim_start().to_string(), State::Inside);
            } else if TAGS[0].starts_with(t) {
                return;
            } else {
                self.state = State::Outside;
            }
        }
        if self.state == State::Inside {
            if let Some((thought, rest)) = self.held.split_once(TAGS[1]) {
                each(true, thought.trim_end());
                (self.held, self.state) = (rest.trim_start().to_string(), State::Outside);
            } else {
                // The end of it may be the beginning of the tag.
                let keep = (0..TAGS[1].len()).rev().find(|n| self.held.ends_with(&TAGS[1][..*n])).unwrap_or(0);
                let rest = self.held.split_off(self.held.len() - keep);
                each(true, &std::mem::replace(&mut self.held, rest));
                return;
            }
        }
        each(false, &std::mem::take(&mut self.held));
    }
    fn end(&mut self, each: &mut dyn FnMut(bool, &str)) {
        each(self.state == State::Inside, &std::mem::take(&mut self.held));
    }
}

fn text(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn count(v: &Value, path: &str) -> u64 {
    v.pointer(path).and_then(Value::as_u64).unwrap_or(0)
}

impl Reading {
    /// Take in a piece. `say` gets text as it comes, and whether it is a thought.
    pub fn part(&mut self, v: &Value, say: &mut dyn FnMut(bool, &str)) -> Result<(), String> {
        if v.get("error").is_some_and(|e| !e.is_null()) {
            return Err(http::complaint(v).map_or("The service reports an error".into(), |c| format!("The service reports an error: {c}")));
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            let cost = u.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
            self.usage = Some(Usage { input: count(u, "/prompt_tokens"), cached: count(u, "/prompt_tokens_details/cached_tokens"), output: count(u, "/completion_tokens"), cost });
        }
        let Some(choice) = v.pointer("/choices/0") else { return Ok(()) };
        if let Some(f) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(f.into());
        }
        let Some(d) = choice.get("delta").or_else(|| choice.get("message")) else { return Ok(()) };
        for name in ["reasoning_content", "reasoning"] {
            let t = text(d.get(name));
            if !t.is_empty() {
                say(true, t);
                // DeepSeek wants it back while it works with tools. Others have their own field for that.
                if name == "reasoning_content" {
                    let all = self.fields.entry(name).or_insert_with(|| "".into());
                    *all = format!("{}{t}", all.as_str().unwrap_or_default()).into();
                }
                break;
            }
        }
        if let Some(Value::Array(more)) = d.get("reasoning_details")
            && let Value::Array(all) = self.fields.entry("reasoning_details").or_insert_with(|| json!([]))
        {
            more.iter().for_each(|m| join(all, m));
        }
        let content = match d.get("content") {
            // Some send it in parts, as they take it.
            Some(Value::Array(parts)) => parts.iter().map(|p| text(p.get("text"))).collect(),
            c => text(c).to_string(),
        };
        let content = if content.is_empty() { text(d.get("refusal")) } else { &content };
        let Self { thinking, text: whole, .. } = self;
        thinking.feed(content, &mut |thought, t| {
            if !thought {
                whole.push_str(t);
            }
            if !t.is_empty() {
                say(thought, t);
            }
        });
        for c in d.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            self.call(c);
        }
        Ok(())
    }

    fn call(&mut self, c: &Value) {
        let (index, id) = (c.get("index").and_then(Value::as_u64), text(c.get("id")));
        let f = c.get("function").unwrap_or(&Value::Null);
        // Some count every call as the first one, and some do not count. Then another id is another call.
        let same = |p: &Part| match index {
            Some(_) => p.index == index && (id.is_empty() || p.id.is_empty() || p.id == id),
            None => !id.is_empty() && p.id == id,
        };
        let i = match self.calls.iter().rposition(same) {
            Some(i) => i,
            None if index.is_none() && id.is_empty() && text(f.get("name")).is_empty() && !self.calls.is_empty() => self.calls.len() - 1,
            None => {
                self.calls.push(Part { index, ..Default::default() });
                self.calls.len() - 1
            }
        };
        let p = &mut self.calls[i];
        if p.id.is_empty() {
            p.id = id.into();
        }
        if p.name.is_empty() {
            p.name = text(f.get("name")).into();
        }
        match f.get("arguments") {
            Some(Value::String(s)) => p.args.push_str(s),
            Some(v @ Value::Object(_)) => p.args = v.to_string(),
            _ => {}
        }
        if let Some(e) = c.get("extra_content") {
            p.extra = Some(e.clone());
        }
    }

    /// The whole answer, once the stream is over. With what to tell the user about how it ended.
    pub fn end(mut self, order: &Order, say: &mut dyn FnMut(bool, &str)) -> Result<(Turn, Option<Usage>, Option<&'static str>), String> {
        let Self { thinking, text: whole, .. } = &mut self;
        thinking.end(&mut |thought, t| {
            if !thought {
                whole.push_str(t);
            }
            if !t.is_empty() {
                say(thought, t);
            }
        });
        self.calls.retain(|c| !c.name.is_empty());
        if self.finish.is_none() && self.text.is_empty() && self.calls.is_empty() {
            return Err("The service gave no answer".into());
        }
        let note = match self.finish.as_deref() {
            Some("length") => Some("The answer was cut off because it got too long for the service"),
            Some("content_filter") => Some("The service held back the rest of the answer"),
            None => Some("The answer may have been cut off"),
            _ => None,
        };
        let mut extra = Map::new();
        let mut calls: Vec<Call> = vec![];
        for (i, p) in self.calls.into_iter().enumerate() {
            let id = if p.id.is_empty() || calls.iter().any(|c| c.id == p.id) { format!("call_{}_{i}", self.text.len()) } else { p.id };
            extra.extend(p.extra.map(|e| (id.clone(), e)));
            calls.push(Call::new(id, p.name, &p.args));
        }
        let raw = (!extra.is_empty() || !self.fields.is_empty()).then(|| Raw { by: order.service.mark(), items: vec![json!({"calls": extra, "fields": self.fields})] });
        Ok((Turn::Assistant { text: self.text, calls, raw }, self.usage, note))
    }
}

/// Pieces of one thought, which OpenRouter numbers.
fn join(all: &mut Vec<Value>, more: &Value) {
    let same = |a: &Value| a.get("index").is_some() && a.get("index") == more.get("index") && a.get("type") == more.get("type");
    let Some((Value::Object(old), Value::Object(new))) = all.iter_mut().rfind(|a| same(a)).map(|a| (a, more)) else { return all.push(more.clone()) };
    for (k, v) in new {
        match (old.get_mut(k), v) {
            (Some(Value::String(a)), Value::String(b)) if matches!(k.as_str(), "text" | "summary" | "data") => a.push_str(b),
            (Some(a), v) if !v.is_null() => *a = v.clone(),
            (None, v) => drop(old.insert(k.clone(), v.clone())),
            _ => {}
        }
    }
}

/// One question and its answer.
pub(super) fn ask(order: &Order, body: &Value, out: &super::Out) -> Result<(Turn, Option<Usage>, Option<&'static str>), http::Failure> {
    let mut r = Reading::default();
    let mut say = |thought: bool, t: &str| out.say(if thought { Event::Thought(t.into()) } else { Event::Text(t.into()) });
    http::stream(&order.service, "chat/completions", body, out, &mut |p| {
        let (http::Piece::Part(v) | http::Piece::Whole(v)) = p;
        r.part(v, &mut say)
    })?;
    r.end(order, &mut say).map_err(http::Failure::new)
}
