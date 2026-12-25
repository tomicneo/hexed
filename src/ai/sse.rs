//! Server-sent events, as every service streams them.

/// Longest event that is read. Whole pictures of code are far shorter.
const LONGEST: usize = 32 << 20;

/// Puts the data of events together from pieces that are cut anywhere.
#[derive(Default)]
pub struct Events {
    rest: Vec<u8>,
    data: String,
    any: bool,
    /// A line ended with `\r`, so a `\n` that follows belongs to it.
    half: bool,
}

impl Events {
    /// Take in more bytes and hand on what each finished event says. `Err`: this is no stream of events.
    pub fn feed(&mut self, bytes: &[u8], each: &mut dyn FnMut(&str)) -> Result<(), String> {
        for part in bytes.split_inclusive(|b| matches!(b, b'\n' | b'\r')) {
            let part = if std::mem::take(&mut self.half) && part[0] == b'\n' { &part[1..] } else { part };
            let Some((end, line)) = part.split_last().filter(|(e, _)| matches!(e, b'\n' | b'\r')) else {
                self.rest.extend(part);
                continue;
            };
            self.half = *end == b'\r';
            self.rest.extend(line);
            let line = std::mem::take(&mut self.rest);
            self.line(&String::from_utf8_lossy(&line), each);
        }
        if self.rest.len() + self.data.len() > LONGEST { Err("The service sent far more than an answer can hold".into()) } else { Ok(()) }
    }

    fn line(&mut self, line: &str, each: &mut dyn FnMut(&str)) {
        if line.is_empty() {
            return self.end(each);
        }
        if let Some(d) = line.strip_prefix("data:") {
            if std::mem::replace(&mut self.any, true) {
                self.data.push('\n');
            }
            self.data.push_str(d.strip_prefix(' ').unwrap_or(d));
        }
    }

    /// The stream is over. Some leave out the empty line behind the last event.
    pub fn end(&mut self, each: &mut dyn FnMut(&str)) {
        if !self.rest.is_empty() {
            let line = std::mem::take(&mut self.rest);
            self.line(&String::from_utf8_lossy(&line), each);
        }
        if std::mem::take(&mut self.any) {
            each(&std::mem::take(&mut self.data));
        }
    }
}

/// Lines of JSON, from pieces that are cut anywhere.
#[derive(Default)]
pub struct Lines(Vec<u8>);

impl Lines {
    pub fn feed(&mut self, bytes: &[u8], each: &mut dyn FnMut(&str)) {
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            self.0.extend(part);
            if part.ends_with(b"\n") {
                self.end(each);
            }
        }
        // A line that never ends is not one.
        if self.0.len() > LONGEST {
            self.0.clear();
        }
    }
    pub fn end(&mut self, each: &mut dyn FnMut(&str)) {
        let line = std::mem::take(&mut self.0);
        let line = String::from_utf8_lossy(&line);
        if !line.trim().is_empty() {
            each(line.trim());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(pieces: &[&[u8]]) -> Vec<String> {
        let (mut e, mut out) = (Events::default(), vec![]);
        for p in pieces {
            e.feed(p, &mut |d| out.push(d.to_string())).unwrap();
        }
        e.end(&mut |d| out.push(d.to_string()));
        out
    }

    #[test]
    fn it_does_not_matter_where_the_stream_is_cut() {
        let s = "event: x\r\ndata: {\"a\":\"größer\"}\r\n\r\n: still here\n\ndata:one\ndata: two\n\ndata: [DONE]".as_bytes();
        let want = ["{\"a\":\"größer\"}", "one\ntwo", "[DONE]"];
        for i in 0..=s.len() {
            for k in i..=s.len() {
                assert_eq!(all(&[&s[..i], &s[i..k], &s[k..]]), want, "cut at {i} and {k}");
            }
        }
    }
}
