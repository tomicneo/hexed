//! Tells the Discord client on this computer what hexed is doing. Knows nothing about the UI.
//!
//! A thread owns the connection, so nothing here ever waits for Discord except `Drop`, briefly.
//! Whatever answers on the pipe is not trusted: every read has a size limit, every answer a
//! deadline, and nothing it sends is used for more than keeping the connection going.
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering::SeqCst},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod frame;
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "unix.rs")]
mod pipe;

use frame::{CLOSE, FRAME, Frames, HANDSHAKE, PING, PONG, encode};
use pipe::Pipe;

/// What shows on the profile, below the application's name.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Activity {
    pub details: String,
    pub state: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Status {
    Off,
    Connecting,
    Connected,
    /// There is no Discord to connect to.
    Missing,
    /// Something is there, but it does not answer as Discord would.
    Silent,
    /// Discord does not know the application ID.
    Refused,
}

const STATUS: [Status; 6] = [Status::Off, Status::Connecting, Status::Connected, Status::Missing, Status::Silent, Status::Refused];

/// How patient the thread is. Tests use shorter times.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Changes are collected this long: an ID being typed, or a program being stepped.
    pub settle: Duration,
    /// Between two updates. Discord allows five in twenty seconds.
    pub spacing: Duration,
    /// For Discord to answer, and to take in what is sent.
    pub answer: Duration,
    /// Before trying to connect again, doubling from the first to the second.
    pub retry: (Duration, Duration),
}

impl Default for Timing {
    fn default() -> Self {
        Self { settle: Duration::from_millis(700), spacing: Duration::from_millis(4500), answer: Duration::from_secs(5), retry: (Duration::from_secs(1), Duration::from_secs(30)) }
    }
}

/// For the parting message, and for the thread to end when hexed does.
const GOODBYE: Duration = Duration::from_millis(150);
const EXIT: Duration = Duration::from_millis(250);

/// hexed's own application at Discord. Its name and icon are what others see there. Not a secret: Discord
/// shows it to everyone who sees the activity.
pub const APP_ID: &str = "1585692446778728560";

type Wish = Option<(String, Activity)>;

enum Event {
    Want(Wish),
    /// From the connection with this number.
    Heard(u64, u32, Vec<u8>),
    Gone(u64),
    Quit,
}

#[derive(Default)]
struct Shared {
    status: AtomicU8,
    /// Whether the status is on screen, so that a change is worth waking the UI for.
    watched: AtomicBool,
}

/// The default one has nowhere to connect to. Only `discord` reaches the real thing, and only
/// `main` calls that, so no test can.
pub struct Presence {
    places: Vec<PathBuf>,
    timing: Timing,
    shared: Arc<Shared>,
    /// The thread, once it was needed. The receiver reports its end.
    thread: Option<(Sender<Event>, Receiver<()>)>,
    want: Wish,
    /// When hexed started, in seconds. Elapsed time counts from here whatever happens later.
    started: u64,
}

impl Default for Presence {
    fn default() -> Self {
        Self::at(vec![], Timing::default())
    }
}

impl Presence {
    /// Discord on this computer. Connects to nothing until `update` asks for something to be shown.
    pub fn discord() -> Self {
        Self::at(pipe::places(|k| std::env::var_os(k).map(PathBuf::from)), Timing::default())
    }

    /// Pipes or sockets to try, in order.
    pub fn at(places: Vec<PathBuf>, timing: Timing) -> Self {
        let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Self { places, timing, shared: Default::default(), thread: None, want: None, started }
    }

    pub fn status(&self) -> Status {
        STATUS[self.shared.status.load(SeqCst) as usize]
    }

    /// Show this activity under this application ID, or nothing at all. Cheap when nothing changed.
    /// `wake` is called from the thread when the status changes while someone is watching.
    pub fn update(&mut self, want: Wish, wake: impl Fn() + Send + 'static) {
        if want == self.want {
            return;
        }
        self.want = want.clone();
        let (tx, _) = self.thread.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let (alive, ended) = mpsc::channel();
            let worker = Worker::new(self.places.clone(), self.timing, self.started, tx.clone(), self.shared.clone(), Box::new(wake));
            thread::spawn(move || {
                worker.run(rx);
                drop(alive);
            });
            (tx, ended)
        });
        let _ = tx.send(Event::Want(want));
    }

    /// Say whether the status is on screen. True when it just came on.
    pub fn watch(&self, on: bool) -> bool {
        !self.shared.watched.swap(on, SeqCst) && on
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        if let Some((tx, ended)) = &self.thread {
            let _ = tx.send(Event::Quit);
            // Discord also clears the activity by itself once the pipe closes, so leaving early does no harm.
            let _ = ended.recv_timeout(EXIT);
        }
    }
}

struct Link {
    pipe: Arc<Pipe>,
    number: u64,
    /// Index of the place it is connected to.
    place: usize,
    since: Instant,
    ready: bool,
    /// When to give up waiting for the answer to the last message.
    due: Option<Instant>,
    shown: Option<Activity>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.pipe.shut();
    }
}

struct Worker {
    places: Vec<PathBuf>,
    timing: Timing,
    started: u64,
    tx: Sender<Event>,
    shared: Arc<Shared>,
    wake: Box<dyn Fn() + Send>,
    want: Wish,
    link: Option<Link>,
    refused: bool,
    /// Counts connections and messages.
    number: u64,
    /// When what is shown first fell behind what is wanted.
    changed: Option<Instant>,
    sent: Option<Instant>,
    retry: Instant,
    pause: Duration,
    /// Place to try first. Moves on when something other than Discord answers.
    first: usize,
}

impl Worker {
    fn new(places: Vec<PathBuf>, timing: Timing, started: u64, tx: Sender<Event>, shared: Arc<Shared>, wake: Box<dyn Fn() + Send>) -> Self {
        let (retry, pause) = (Instant::now(), timing.retry.0);
        Self { places, timing, started, tx, shared, wake, want: None, link: None, refused: false, number: 0, changed: None, sent: None, retry, pause, first: 0 }
    }

    fn run(mut self, rx: Receiver<Event>) {
        loop {
            // Sleeps until there is something to do, however long that takes.
            let event = match self.step(Instant::now()) {
                Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(e) => e,
                    Err(_) => continue,
                },
                None => match rx.recv() {
                    Ok(e) => e,
                    Err(_) => return,
                },
            };
            let current = |n| self.link.as_ref().is_some_and(|l| l.number == n);
            match event {
                Event::Want(w) => self.wish(w),
                Event::Heard(n, op, data) if current(n) => self.heard(op, &data),
                Event::Gone(n) if current(n) => self.lost(if self.link.as_ref().is_some_and(|l| l.ready) { Status::Missing } else { Status::Silent }),
                Event::Heard(..) | Event::Gone(_) => {}
                Event::Quit => return self.leave(),
            }
        }
    }

    /// Do what is due. Returns when to look again, or `None` to wait for an event.
    fn step(&mut self, now: Instant) -> Option<Instant> {
        let (_, activity) = self.want.as_ref()?;
        if self.refused {
            return None;
        }
        let Some(link) = &self.link else {
            if now >= self.retry {
                self.connect();
                return Some(now);
            }
            return Some(self.retry);
        };
        if let Some(due) = link.due {
            if now >= due {
                self.lost(Status::Silent);
                return Some(now);
            }
            return Some(due);
        }
        if link.shown.as_ref() == Some(activity) {
            self.changed = None;
            return None;
        }
        let settled = *self.changed.get_or_insert(now) + self.timing.settle;
        let due = self.sent.map_or(settled, |s| settled.max(s + self.timing.spacing));
        if now >= due {
            let activity = activity.clone();
            self.show(activity);
            return Some(now);
        }
        Some(due)
    }

    fn wish(&mut self, want: Wish) {
        let now = Instant::now();
        let id = |w: &Wish| w.as_ref().map(|w| w.0.clone());
        let same = id(&want) == id(&self.want);
        self.want = want;
        self.changed.get_or_insert(now);
        if !same {
            self.leave();
            (self.refused, self.first) = (false, 0);
            (self.retry, self.pause) = (now + self.timing.settle, self.timing.retry.0);
            self.set(if self.want.is_some() { Status::Connecting } else { Status::Off });
        }
    }

    fn set(&self, s: Status) {
        if self.shared.status.swap(s as u8, SeqCst) != s as u8 && self.shared.watched.load(SeqCst) {
            (self.wake)();
        }
    }

    fn connect(&mut self) {
        let n = self.places.len();
        let found = (0..n).map(|i| (self.first + i) % n).find_map(|i| Some((i, Pipe::open(&self.places[i]).ok()?)));
        let Some((place, pipe)) = found else { return self.lost(Status::Missing) };
        let pipe = Arc::new(pipe);
        self.number += 1;
        let (number, reader, tx) = (self.number, pipe.clone(), self.tx.clone());
        thread::spawn(move || {
            let _ = listen(&reader, |op, data| tx.send(Event::Heard(number, op, data)).is_ok());
            let _ = tx.send(Event::Gone(number));
        });
        self.link = Some(Link { pipe, number, place, since: Instant::now(), ready: false, due: None, shown: None });
        let id = self.want.as_ref().map_or("", |w| &w.0);
        self.send(encode(HANDSHAKE, &json!({ "v": 1, "client_id": id })));
    }

    /// Send something that has to be answered.
    fn send(&mut self, bytes: Vec<u8>) {
        let Some(link) = &mut self.link else { return };
        link.due = Some(Instant::now() + self.timing.answer);
        if link.pipe.write(&bytes, self.timing.answer).is_err() {
            self.lost(Status::Silent);
        }
    }

    fn show(&mut self, activity: Activity) {
        self.number += 1;
        let bytes = encode(FRAME, &message(Some(&activity), self.started, self.number));
        if let Some(link) = &mut self.link {
            link.shown = Some(activity);
        }
        (self.sent, self.changed) = (Some(Instant::now()), None);
        self.send(bytes);
    }

    fn heard(&mut self, op: u32, data: &[u8]) {
        let Some(link) = &mut self.link else { return };
        let Ok(v) = serde_json::from_slice::<Value>(data) else { return self.lost(Status::Silent) };
        match op {
            PING => {
                if link.pipe.write(&encode(PONG, &v), self.timing.answer).is_err() {
                    self.lost(Status::Silent);
                }
            }
            CLOSE if v["code"] == 4000 => self.refuse(),
            CLOSE => {
                let ready = link.ready;
                self.lost(if ready { Status::Missing } else { Status::Silent });
            }
            FRAME if !link.ready => match v["evt"].as_str() {
                Some("READY") => {
                    (link.ready, link.due) = (true, None);
                    self.set(Status::Connected);
                }
                Some("ERROR") if v["data"]["code"] == 4007 => self.refuse(),
                _ => self.lost(Status::Silent),
            },
            // The answer to an update. An error means it was not shown, and it would not be the next time either.
            FRAME if v["nonce"].as_str().is_some_and(|n| n == self.number.to_string()) => link.due = None,
            _ => {}
        }
    }

    fn refuse(&mut self) {
        self.link = None;
        self.refused = true;
        self.set(Status::Refused);
    }

    /// There is no connection, or not any more. Try again later, less often each time.
    fn lost(&mut self, status: Status) {
        if let Some(link) = self.link.take() {
            if !link.ready {
                self.first = link.place + 1;
            } else if link.since.elapsed() > self.timing.retry.1 {
                self.pause = self.timing.retry.0;
            }
        }
        self.retry = Instant::now() + self.pause;
        self.pause = (self.pause * 2).min(self.timing.retry.1);
        self.set(status);
    }

    /// Clear what is shown and disconnect.
    fn leave(&mut self) {
        let Some(link) = self.link.take() else { return };
        let mut bytes = vec![];
        if link.shown.is_some() {
            self.number += 1;
            bytes = encode(FRAME, &message(None, self.started, self.number));
        }
        bytes.extend(encode(CLOSE, &json!({})));
        let _ = link.pipe.write(&bytes, GOODBYE);
    }
}

/// Pass on whole frames until the connection ends or stops making sense.
fn listen(pipe: &Pipe, mut pass: impl FnMut(u32, Vec<u8>) -> bool) -> io::Result<()> {
    /// Discord sends a handful of frames a minute. More than this in ten seconds is not Discord.
    const MANY: u32 = 100;
    let mut frames = Frames::default();
    let mut buf = [0; 4096];
    let (mut since, mut count) = (Instant::now(), 0);
    loop {
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        frames.push(&buf[..n]);
        while let Some((op, data)) = frames.next()? {
            if since.elapsed().as_secs() >= 10 {
                (since, count) = (Instant::now(), 0);
            }
            count += 1;
            if count > MANY || !pass(op, data) {
                return Ok(());
            }
        }
    }
}

fn message(activity: Option<&Activity>, started: u64, nonce: u64) -> Value {
    let activity = activity.map(|a| {
        let mut v = json!({ "timestamps": { "start": started }, "instance": false });
        for (key, text) in [("details", &a.details), ("state", &a.state)] {
            if let Some(t) = fit(text) {
                v[key] = t.into();
            }
        }
        v
    });
    json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": activity }, "nonce": nonce.to_string() })
}

/// Discord takes 2 to 128 characters, and does not say how it counts, so this counts the strictest way.
fn fit(text: &str) -> Option<String> {
    const MAX: usize = 128;
    // Direction overrides, which file names use to look harmless, would reach beyond the name.
    let clean: String = text.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')).collect();
    let clean = clean.trim();
    let units = |s: &str| s.encode_utf16().count();
    if units(clean) <= MAX {
        return (clean.chars().count() >= 2).then(|| clean.into());
    }
    let mut used = 1;
    let mut out: String = clean.chars().take_while(|c| { used += c.len_utf16(); used <= MAX }).collect();
    out.push('…');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fits_what_discord_takes() {
        assert_eq!(fit(""), None);
        assert_eq!(fit(" a\n"), None);
        assert_eq!(fit("ab"), Some("ab".into()));
        assert_eq!(fit("a\u{7}b\r\n"), Some("ab".into()));
        assert_eq!(fit("inv\u{202E}fdp.exe"), Some("invfdp.exe".into()));
        assert_eq!(fit(&"x".repeat(128)).unwrap().len(), 128);
        for long in ["x".repeat(129), "é".repeat(500), "😀".repeat(500)] {
            let t = fit(&long).unwrap();
            assert!(t.ends_with('…') && (127..=128).contains(&t.encode_utf16().count()), "{t}");
        }
    }

    #[test]
    fn messages_are_what_discord_expects() {
        let a = Activity { details: "Reversing an x64 executable".into(), state: String::new() };
        assert_eq!(
            message(Some(&a), 1_700_000_000, 7),
            json!({ "cmd": "SET_ACTIVITY", "nonce": "7", "args": { "pid": std::process::id(), "activity": {
                "details": "Reversing an x64 executable", "timestamps": { "start": 1_700_000_000 }, "instance": false } } })
        );
        assert_eq!(message(None, 0, 8)["args"]["activity"], Value::Null);
    }

    /// The ID of an application is a 64-bit number that has 17 digits or more by now.
    #[test]
    fn hexed_has_an_id() {
        assert!((17..=20).contains(&APP_ID.len()) && APP_ID.parse::<u64>().is_ok_and(|n| n.to_string() == APP_ID));
    }

    /// Looks at the names only. Nothing here opens them.
    #[test]
    fn the_default_goes_nowhere() {
        assert!(Presence::default().places.is_empty());
        let real = pipe::places(|_| None);
        assert!(real.len() >= 10 && real.iter().all(|p| p.to_string_lossy().contains("discord-ipc-")));
    }

    #[test]
    fn default_spacing_keeps_to_the_limit() {
        assert!(Timing::default().spacing * 5 > Duration::from_secs(20));
    }
}
