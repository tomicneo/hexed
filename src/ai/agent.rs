//! Asks a service, has its calls carried out, and asks again with what came of them, until it is done.
use super::{Event, Kind, Order, Out, Turn, chat, mend, responses};
use serde_json::Value;

/// What a request can do without, by the word that a service refuses it with.
const OPTIONAL: [(&str, &str); 6] = [
    ("stream_options", "/stream_options"),
    ("encrypted", "/include"),
    ("include", "/include"),
    ("summary", "/reasoning/summary"),
    ("reasoning_effort", "/reasoning_effort"),
    ("store", "/store"),
];
/// Bytes that a token stands for. Listings and hex have more tokens than prose.
const PER_TOKEN: usize = 3;

pub fn run(order: Order, out: &Out) -> Result<(), String> {
    let extra: Value = match order.service.extra.trim() {
        "" => Value::Null,
        t => serde_json::from_str(t).ok().filter(Value::is_object).ok_or("What is added to every request must be a JSON object, such as {\"temperature\": 0}")?,
    };
    let mut turns = order.turns.clone();
    mend(&mut turns, &[]);
    let mut without: Vec<&str> = vec![];
    while !out.stop.is() {
        fit(&mut turns, order.service.room.max(4) as usize * 1000 * PER_TOKEN);
        let (said, usage, note) = loop {
            let mut body = if order.service.kind == Kind::Responses { responses::body(&order, &turns) } else { chat::body(&order, &turns) };
            merge(&mut body, &extra);
            without.iter().for_each(|w| remove(&mut body, w));
            let r = if order.service.kind == Kind::Responses { responses::ask(&order, &body, out) } else { chat::ask(&order, &body, out) };
            match r {
                Ok(r) => break r,
                Err(_) if out.stop.is() => return Ok(()),
                // Not every service knows everything that OpenAI does.
                Err(f) if matches!(f.status, 400 | 422) => match OPTIONAL.iter().find(|(word, at)| f.text.contains(word) && !without.contains(at) && body.pointer(at).is_some()) {
                    Some((_, at)) => without.push(at),
                    None => return Err(f.text),
                },
                Err(f) => return Err(f.text),
            }
        };
        if let Some(u) = usage {
            out.say(Event::Usage(u));
        }
        if let Some(n) = note {
            out.say(Event::Note(n.into()));
        }
        let Turn::Assistant { calls, .. } = &said else { return Ok(()) };
        let calls = calls.clone();
        turns.push(said.clone());
        out.say(Event::Turn(said));
        if calls.is_empty() {
            return Ok(());
        }
        let mut results = vec![];
        for c in calls {
            let id = c.id.clone();
            match out.ask(c) {
                Some(a) => results.push((id, a)),
                None => break,
            }
        }
        // What was done is known also if the rest was stopped.
        let results = Turn::Results(results);
        turns.push(results.clone());
        out.say(Event::Turn(results));
    }
    Ok(())
}

/// Put the fields of `more` over those of `body`. `null` takes one out.
fn merge(body: &mut Value, more: &Value) {
    let (Some(body), Some(more)) = (body.as_object_mut(), more.as_object()) else { return };
    for (k, v) in more {
        match v {
            Value::Null => drop(body.remove(k)),
            Value::Object(_) if body.get(k).is_some_and(Value::is_object) => merge(body.get_mut(k).unwrap(), v),
            v => drop(body.insert(k.clone(), v.clone())),
        }
    }
}

fn remove(body: &mut Value, at: &str) {
    let Some((parent, name)) = at.rsplit_once('/') else { return };
    if let Some(o) = body.pointer_mut(parent).and_then(Value::as_object_mut) {
        o.remove(name);
    }
}

fn weight(t: &Turn) -> usize {
    match t {
        Turn::User(s) => s.len(),
        Turn::Assistant { text, calls, raw } => raw.as_ref().map_or(0, |r| r.items.iter().map(|i| i.to_string().len()).sum::<usize>()).max(text.len() + calls.iter().map(|c| c.name.len() + c.args().len()).sum::<usize>()),
        Turn::Results(all) => all.iter().map(|r| r.1.text.len()).sum(),
    }
}

/// Make a conversation fit: first old results go, which can be had again, then whole messages with all that
/// belongs to them. The last message always stays.
pub fn fit(turns: &mut Vec<Turn>, room: usize) {
    const GONE: &str = "[Left out to save room. Call the tool again if this is needed]";
    let mut size: usize = turns.iter().map(weight).sum();
    if size <= room {
        return;
    }
    // Some more than needed, so that the next request can be like this one for a while.
    let goal = room / 4 * 3;
    let recent = turns.len().saturating_sub(4);
    for t in &mut turns[..recent] {
        if let Turn::Results(all) = t {
            for (_, a) in all.iter_mut().filter(|r| r.1.text.len() > 200) {
                if size <= goal {
                    return;
                }
                size -= a.text.len() - GONE.len();
                a.text = GONE.into();
            }
        }
    }
    while size > goal {
        let Some(next) = turns.iter().skip(1).position(|t| matches!(t, Turn::User(_))).map(|i| i + 1) else { return };
        size -= turns.drain(..next).map(|t| weight(&t)).sum::<usize>();
    }
}

