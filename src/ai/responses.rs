//! The Responses API. What the model thinks comes sealed and goes back as it came, since nothing is kept
//! at the service.
use super::{Call, Event, Order, Out, Raw, Turn, Usage, chat::{count, said}, http, tools::Tool};
use serde_json::{Value, json};

pub fn body(order: &Order, turns: &[Turn]) -> Value {
    let s = &order.service;
    let mut input: Vec<Value> = vec![];
    for t in turns {
        match t {
            Turn::User(text) => input.push(json!({"role": "user", "content": text})),
            Turn::Assistant { raw: Some(r), .. } if r.by == s.mark() => input.extend(r.items.iter().cloned()),
            Turn::Assistant { text, calls, .. } => {
                if !text.is_empty() {
                    input.push(json!({"role": "assistant", "content": text}));
                }
                input.extend(calls.iter().map(|c| json!({"type": "function_call", "call_id": c.id, "name": c.name, "arguments": c.args()})));
            }
            Turn::Results(all) => input.extend(all.iter().map(|(id, a)| json!({"type": "function_call_output", "call_id": id, "output": said(a)}))),
        }
    }
    let mut body = json!({"model": s.model.trim(), "instructions": order.system, "input": input, "stream": true, "store": false, "include": ["reasoning.encrypted_content"]});
    if !order.tools.is_empty() {
        body["tools"] = order.tools.iter().map(|t: &&Tool| json!({"type": "function", "name": t.name, "description": t.about, "parameters": t.schema(), "strict": false})).collect();
    }
    if !s.effort.is_empty() {
        body["reasoning"] = json!({"effort": s.effort, "summary": "auto"});
    }
    body
}

#[derive(Default)]
pub struct Reading {
    items: Vec<Value>,
    /// Whether any text came piece by piece.
    streamed: bool,
    /// The answer as a whole, which comes last.
    whole: Option<Value>,
}

fn text<'a>(v: &'a Value, field: &str) -> &'a str {
    v.get(field).and_then(Value::as_str).unwrap_or_default()
}

impl Reading {
    pub fn part(&mut self, v: &Value, say: &mut dyn FnMut(bool, &str)) -> Result<(), String> {
        let wrong = |v: &Value| http::complaint(v).map_or("The service reports an error".into(), |c| format!("The service reports an error: {c}"));
        match text(v, "type") {
            "response.output_text.delta" | "response.refusal.delta" => {
                self.streamed = true;
                say(false, text(v, "delta"));
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => say(true, text(v, "delta")),
            // Between two thoughts there is only this.
            "response.reasoning_summary_part.added" if count(v, "/summary_index") > 0 => say(true, "\n\n"),
            "response.output_item.done" => self.items.extend(v.get("item").cloned()),
            "response.completed" | "response.incomplete" => self.whole = v.get("response").cloned(),
            "response.failed" => return Err(wrong(v.get("response").unwrap_or(v))),
            "error" => return Err(wrong(v)),
            _ if v.get("error").is_some_and(|e| !e.is_null()) => return Err(wrong(v)),
            // Without a stream, this is the answer.
            "" if v.get("output").is_some() => self.whole = Some(v.clone()),
            _ => {}
        }
        Ok(())
    }

    pub fn end(self, order: &Order, say: &mut dyn FnMut(bool, &str)) -> Result<(Turn, Option<Usage>, Option<&'static str>), String> {
        let whole = self.whole.as_ref();
        let items = match whole.and_then(|w| w.get("output")?.as_array()).filter(|_| self.items.is_empty()) {
            Some(all) => all.clone(),
            None => self.items,
        };
        let (mut said, mut calls) = (String::new(), vec![]);
        for i in &items {
            match text(i, "type") {
                "message" => {
                    for p in i.get("content").and_then(Value::as_array).into_iter().flatten() {
                        said.push_str(if text(p, "type") == "refusal" { text(p, "refusal") } else { text(p, "text") });
                    }
                }
                "function_call" => calls.push(Call::new(text(i, "call_id"), text(i, "name"), text(i, "arguments"))),
                _ => {}
            }
        }
        if whole.is_none() && items.is_empty() {
            return Err(if self.streamed { "The connection broke off in the middle of the answer" } else { "The service gave no answer" }.into());
        }
        if !self.streamed && !said.is_empty() {
            say(false, &said);
        }
        let usage = whole.and_then(|w| w.get("usage")).filter(|u| u.is_object());
        let usage = usage.map(|u| Usage { input: count(u, "/input_tokens"), cached: count(u, "/input_tokens_details/cached_tokens"), output: count(u, "/output_tokens"), cost: 0.0 });
        let note = match whole.map(|w| text(w, "status")) {
            Some("incomplete") => Some(if whole.unwrap().pointer("/incomplete_details/reason").and_then(Value::as_str) == Some("content_filter") { "The service held back the rest of the answer" } else { "The answer was cut off because it got too long for the service" }),
            None => Some("The answer may have been cut off"),
            _ => None,
        };
        let raw = Raw { by: order.service.mark(), items: items.into_iter().filter_map(back).collect() };
        Ok((Turn::Assistant { text: said, calls, raw: Some(raw) }, usage, note))
    }
}

/// An item as it can be sent back. The service has kept nothing, so it knows none of its ids any more, and
/// a thought that is not sealed is of no use to it.
fn back(mut item: Value) -> Option<Value> {
    if text(&item, "type") == "reasoning" && text(&item, "encrypted_content").is_empty() {
        return None;
    }
    let o = item.as_object_mut()?;
    o.remove("id");
    o.remove("status");
    Some(item)
}

pub(super) fn ask(order: &Order, body: &Value, out: &Out) -> Result<(Turn, Option<Usage>, Option<&'static str>), http::Failure> {
    let mut r = Reading::default();
    let mut say = |thought: bool, t: &str| out.say(if thought { Event::Thought(t.into()) } else { Event::Text(t.into()) });
    http::stream(&order.service, "responses", body, out, &mut |p| {
        let (http::Piece::Part(v) | http::Piece::Whole(v)) = p;
        r.part(v, &mut say)
    })?;
    r.end(order, &mut say).map_err(http::Failure::new)
}
