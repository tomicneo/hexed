//! Discord's framing: opcode, length and JSON, the numbers being 32-bit little-endian.
use serde_json::Value;
use std::io;

pub const HANDSHAKE: u32 = 0;
pub const FRAME: u32 = 1;
pub const CLOSE: u32 = 2;
pub const PING: u32 = 3;
pub const PONG: u32 = 4;

/// Far more than Discord ever sends.
const MAX: usize = 64 << 10;

pub fn encode(op: u32, v: &Value) -> Vec<u8> {
    let data = v.to_string();
    let mut out = op.to_le_bytes().to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data.as_bytes());
    out
}

/// Puts frames back together from pieces of any size.
#[derive(Default)]
pub struct Frames(Vec<u8>);

impl Frames {
    pub fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
    }

    /// The next whole frame. Fails as soon as the header is one that Discord would not send,
    /// so no more than one frame is ever held.
    pub fn next(&mut self) -> io::Result<Option<(u32, Vec<u8>)>> {
        let Some((head, rest)) = self.0.split_first_chunk::<8>() else { return Ok(None) };
        let [op, len] = [0, 4].map(|i| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]));
        if op > PONG || len as usize > MAX {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let Some(data) = rest.get(..len as usize) else { return Ok(None) };
        let data = data.to_vec();
        self.0.drain(..8 + data.len());
        Ok(Some((op, data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn layout() {
        assert_eq!(encode(HANDSHAKE, &json!({ "v": 1 })), b"\0\0\0\0\x07\0\0\0{\"v\":1}");
        // The length is in bytes, not characters.
        assert_eq!(encode(FRAME, &json!("é"))[4..8], [4, 0, 0, 0]);
    }

    #[test]
    fn frames_survive_any_split() {
        let sent = [(FRAME, json!({ "a": "é" })), (PING, json!({})), (CLOSE, json!({ "code": 4000 }))];
        let bytes: Vec<u8> = sent.iter().flat_map(|(op, v)| encode(*op, v)).collect();
        for size in 1..=bytes.len() {
            let mut f = Frames::default();
            let mut got = vec![];
            for piece in bytes.chunks(size) {
                f.push(piece);
                while let Some((op, d)) = f.next().unwrap() {
                    got.push((op, serde_json::from_slice::<Value>(&d).unwrap()));
                }
            }
            assert_eq!(got, sent, "pieces of {size}");
            assert!(f.0.is_empty());
        }
    }

    #[test]
    fn nonsense_is_refused_from_the_header_alone() {
        let head = |op: u32, len: u32| [op.to_le_bytes(), len.to_le_bytes()].concat();
        for bad in [head(FRAME, MAX as u32 + 1), head(FRAME, u32::MAX), head(5, 0), b"HTTP/1.1 400".to_vec()] {
            let mut f = Frames::default();
            f.push(&bad);
            assert!(f.next().is_err(), "{bad:?}");
        }
        let mut f = Frames::default();
        f.push(&head(FRAME, MAX as u32));
        assert_eq!(f.next().unwrap(), None);
        f.push(&vec![b' '; MAX]);
        assert_eq!(f.next().unwrap().unwrap().1.len(), MAX);
    }
}
