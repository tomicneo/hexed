//! What hexed and its helper say to each other. Every message is its length, then JSON or, for
//! bytes of the image, just those.
use super::*;
use serde::de::DeserializeOwned;
use std::io::{self, Read, Write};

/// The first thing a helper says. Anything else was not started from this very program.
pub const HELLO: &str = concat!("hexed decompiler ", env!("CARGO_PKG_VERSION"));

/// Longer than anything there is to say. A pipe that carries something else would ask for more.
const MOST: usize = 256 << 20;

#[derive(Serialize, Deserialize, Debug)]
pub struct Order {
    pub layout: Layout,
    pub function: u64,
    pub instructions: u32,
    pub columns: u32,
    /// Whether the blocks are wanted too.
    #[serde(default)]
    pub boxes: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub enum Say {
    /// Answered with the bytes there are.
    Bytes(u64, u32),
    /// Answered with a list of `Option<Thing>`.
    Things(Vec<u64>),
    /// Answered with a name and a `Function`.
    Called(u64),
    /// Answered with an `Option<Shape>`.
    Shape(String),
    /// Answered with a `Frame`.
    Frame(u64),
    /// Answered with an `Option<Lead>`.
    Lead(String, i64, bool),
    Done(Box<Result<Pseudo, String>>),
}

pub fn send(to: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    // In one piece, as every write to a pipe wakes the other side.
    let mut message = Vec::with_capacity(4 + bytes.len());
    message.extend((bytes.len() as u32).to_le_bytes());
    message.extend(bytes);
    to.write_all(&message)?;
    to.flush()
}

pub fn tell(to: &mut dyn Write, what: &impl Serialize) -> io::Result<()> {
    send(to, &serde_json::to_vec(what)?)
}

pub fn receive(from: &mut dyn Read) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    from.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MOST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn hear<T: DeserializeOwned>(from: &mut dyn Read) -> io::Result<T> {
    Ok(serde_json::from_slice(&receive(from)?)?)
}
