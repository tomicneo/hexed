//! A stand-in for Discord, on a pipe or socket of its own. Nothing here can meet the real one:
//! every name is made in `place`, and carries this process's ID.
#![allow(dead_code)]
use hexed::presence::Timing;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

pub const ID: &str = "123456789012345678";
/// Longest wait for something that should happen, on a machine that may be busy.
pub const LONG: Duration = Duration::from_secs(20);

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Like the real thing, only in a hurry. Not for answers, which take a busy machine a while.
pub fn quick() -> Timing {
    Timing { settle: ms(20), spacing: ms(150), answer: LONG, retry: (ms(20), ms(80)) }
}

/// A name nobody else uses.
pub fn place() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!("hexed-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
    let path = if cfg!(windows) { format!(r"\\?\pipe\{name}").into() } else { std::env::temp_dir().join(name) };
    assert!(!path.to_string_lossy().contains("discord-ipc"));
    path
}

/// Call `f` until it returns something or time is up.
pub fn wait<T>(limit: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(ms(1));
    }
}

pub struct Server {
    pub path: PathBuf,
    listener: Option<os::Listener>,
}

impl Server {
    pub fn new() -> Self {
        Self::on(place())
    }
    pub fn on(path: PathBuf) -> Self {
        let listener = Some(os::Listener::new(&path));
        Self { path, listener }
    }
    /// The next client, if one comes in time.
    pub fn client(&mut self, within: Duration) -> Option<Client> {
        let l = self.listener.get_or_insert_with(|| os::Listener::new(&self.path));
        let stream = wait(within, || l.accept())?;
        // On Windows a listener becomes the connection, so the next client needs another.
        if cfg!(windows) {
            self.listener = None;
        }
        Some(Client { stream, buf: vec![] })
    }
    /// The next client, greeted as Discord would. Returns its handshake too.
    pub fn welcome(&mut self) -> (Client, Value) {
        let mut c = self.client(LONG).expect("nobody connected");
        let (op, hello) = c.frame(LONG).expect("no handshake");
        assert_eq!(op, 0);
        c.send(1, &json!({ "cmd": "DISPATCH", "evt": "READY", "nonce": null, "data": { "v": 1, "user": { "id": "1", "username": "nobody" } } }));
        (c, hello)
    }
}

pub struct Client {
    stream: os::Stream,
    buf: Vec<u8>,
}

impl Client {
    /// The next frame, or `None` when time is up or the client has gone.
    pub fn frame(&mut self, within: Duration) -> Option<(u32, Value)> {
        let frame = wait(within, || {
            let open = self.fill();
            let word = |b: &[u8], at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().unwrap()));
            if let (Some(op), Some(len)) = (word(&self.buf, 0), word(&self.buf, 4))
                && self.buf.len() >= 8 + len as usize
            {
                let data: Vec<u8> = self.buf.drain(..8 + len as usize).skip(8).collect();
                return Some(Some((op, serde_json::from_slice(&data).unwrap())));
            }
            (!open).then_some(None)
        });
        frame.flatten()
    }
    fn fill(&mut self) -> bool {
        let mut b = [0; 4096];
        loop {
            match self.stream.read(&mut b) {
                os::Read::Some(n) => self.buf.extend(&b[..n]),
                os::Read::Nothing => return true,
                os::Read::Closed => return false,
            }
        }
    }
    /// The activity in the next update, which is answered. `Null` when it was cleared.
    pub fn update(&mut self, within: Duration) -> Option<Value> {
        let (op, v) = self.frame(within)?;
        assert_eq!((op, v["cmd"].as_str()), (1, Some("SET_ACTIVITY")), "{v}");
        assert_eq!(v["args"]["pid"], std::process::id());
        self.send(1, &json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": v["nonce"], "data": {} }));
        Some(v["args"]["activity"].clone())
    }
    /// Whether the client leaves in time, whatever it says before.
    pub fn leaves(&mut self, within: Duration) -> bool {
        wait(within, || {
            self.buf.clear();
            (!self.fill()).then_some(())
        })
        .is_some()
    }
    pub fn send(&mut self, op: u32, v: &Value) {
        let data = v.to_string();
        self.send_raw(&[&op.to_le_bytes(), &(data.len() as u32).to_le_bytes(), data.as_bytes()].concat());
    }
    /// Fails quietly when the client has gone.
    pub fn send_raw(&mut self, bytes: &[u8]) {
        self.stream.write(bytes);
    }
}

#[cfg(windows)]
mod os {
    use std::{
        ffi::c_void,
        io::Error,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
        },
        path::Path,
        ptr::null_mut,
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, max: u32, out: u32, into: u32, timeout: u32, security: *mut c_void) -> RawHandle;
        fn ConnectNamedPipe(pipe: RawHandle, o: *mut c_void) -> i32;
        fn ReadFile(file: RawHandle, to: *mut u8, len: u32, done: *mut u32, o: *mut c_void) -> i32;
        fn WriteFile(file: RawHandle, from: *const u8, len: u32, done: *mut u32, o: *mut c_void) -> i32;
    }

    pub enum Read {
        Some(usize),
        Nothing,
        Closed,
    }
    pub struct Listener(Option<OwnedHandle>);
    pub struct Stream(OwnedHandle);

    fn code() -> i32 {
        Error::last_os_error().raw_os_error().unwrap()
    }

    impl Listener {
        pub fn new(path: &Path) -> Self {
            let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            // Both ways, never waiting, and out of reach of other computers. The buffer towards
            // the server is small, so that one that does not read is noticed.
            let h = unsafe { CreateNamedPipeW(name.as_ptr(), 3, 1 | 8, 255, 1 << 17, 512, 0, null_mut()) };
            assert!(h as isize != -1, "{}", Error::last_os_error());
            Self(Some(unsafe { OwnedHandle::from_raw_handle(h) }))
        }
        pub fn accept(&mut self) -> Option<Stream> {
            let h = self.0.as_ref()?.as_raw_handle();
            let ok = unsafe { ConnectNamedPipe(h, null_mut()) } != 0;
            // Connected, or connected and gone again. Anything else means nobody has come yet.
            (!ok && matches!(code(), 535 | 232)).then(|| Stream(self.0.take().unwrap()))
        }
    }
    impl Stream {
        pub fn read(&mut self, b: &mut [u8]) -> Read {
            let mut n = 0;
            if unsafe { ReadFile(self.0.as_raw_handle(), b.as_mut_ptr(), b.len() as u32, &mut n, null_mut()) } != 0 {
                return Read::Some(n as usize);
            }
            if code() == 232 { Read::Nothing } else { Read::Closed }
        }
        pub fn write(&mut self, b: &[u8]) {
            let mut n = 0;
            unsafe { WriteFile(self.0.as_raw_handle(), b.as_ptr(), b.len() as u32, &mut n, null_mut()) };
        }
    }
}

#[cfg(unix)]
mod os {
    use std::{
        io::{ErrorKind, Read as _, Write},
        os::unix::net::{UnixListener, UnixStream},
        path::{Path, PathBuf},
    };

    pub enum Read {
        Some(usize),
        Nothing,
        Closed,
    }
    pub struct Listener(UnixListener, PathBuf);
    pub struct Stream(UnixStream);

    impl Listener {
        pub fn new(path: &Path) -> Self {
            let l = UnixListener::bind(path).unwrap();
            l.set_nonblocking(true).unwrap();
            Self(l, path.into())
        }
        pub fn accept(&mut self) -> Option<Stream> {
            let s = self.0.accept().ok()?.0;
            s.set_nonblocking(true).unwrap();
            Some(Stream(s))
        }
    }
    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.1);
        }
    }
    impl Stream {
        pub fn read(&mut self, b: &mut [u8]) -> Read {
            match self.0.read(b) {
                Ok(0) => Read::Closed,
                Ok(n) => Read::Some(n),
                Err(e) if e.kind() == ErrorKind::WouldBlock => Read::Nothing,
                Err(_) => Read::Closed,
            }
        }
        pub fn write(&mut self, b: &[u8]) {
            let _ = self.0.write_all(b);
        }
    }
}
