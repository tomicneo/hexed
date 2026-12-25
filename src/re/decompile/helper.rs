//! The other process: one function after another, until hexed closes the pipe.
use super::{engine, wire::*};
use std::{
    io::{BufReader, Read, Write, stdin, stdout},
    sync::{Arc, Mutex},
    thread,
};

/// The way back to hexed, one question at a time.
pub struct Line(Mutex<(Box<dyn Read + Send>, Box<dyn Write + Send>)>);

impl Line {
    pub fn ask<T: serde::de::DeserializeOwned>(&self, say: Say) -> T {
        serde_json::from_slice(&self.exchange(&say)).unwrap_or_else(|_| gone())
    }

    pub fn bytes(&self, va: u64, len: u32) -> Vec<u8> {
        self.exchange(&Say::Bytes(va, len))
    }

    fn exchange(&self, say: &Say) -> Vec<u8> {
        let mut line = self.0.lock().unwrap_or_else(|e| e.into_inner());
        tell(&mut line.1, say).and_then(|_| receive(&mut line.0)).unwrap_or_else(|_| gone())
    }
}

/// Nobody is left to work for.
fn gone() -> ! {
    std::process::exit(0)
}

/// Works until hexed is done with it, then ends the process.
pub fn serve() -> ! {
    // Panics are told to hexed; nobody reads a report of them here.
    std::panic::set_hook(Box::new(|_| {}));
    // Deeply nested code takes a lot of stack. Only what is used takes memory.
    let work = thread::Builder::new().stack_size(256 << 20).spawn(|| {
        let line = Arc::new(Line(Mutex::new((Box::new(BufReader::new(stdin())), Box::new(stdout())))));
        {
            let mut line = line.0.lock().unwrap();
            send(&mut line.1, HELLO.as_bytes()).unwrap_or_else(|_| gone());
        }
        loop {
            let order: Order = hear(&mut line.0.lock().unwrap_or_else(|e| e.into_inner()).0).unwrap_or_else(|_| gone());
            let done = engine::decompile(&order, &line);
            tell(&mut line.0.lock().unwrap_or_else(|e| e.into_inner()).1, &Say::Done(Box::new(done))).unwrap_or_else(|_| gone());
        }
    });
    let _ = work.map(|w| w.join());
    gone()
}
