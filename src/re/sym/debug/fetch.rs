//! Gets a PDB from a symbol server.
use super::{PdbId, Token, clean, open, packed, pdb, unpack};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};

/// The format itself cannot hold more.
const LARGEST: u64 = 4 << 30;
const CANCELLED: &str = "The download was cancelled";

/// Deletes an unfinished file, whatever goes wrong.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Partial {
    fn new(folder: &Path) -> Result<(Self, File), String> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let path = folder.join(format!("download-{}-{}.part", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let file = fs::create_dir_all(folder).and_then(|_| File::create(&path)).map_err(|e| format!("{} cannot be written to: {e}", folder.display()))?;
        Ok((Self(path), file))
    }
}

/// Whether something can be the address of a symbol server, or what is wrong with it. Asks nobody.
pub fn usable(server: &str) -> Result<(), &'static str> {
    let server = server.trim();
    if server.is_empty() {
        return Err("No symbol server is set");
    }
    let Some(host) = server.strip_prefix("https://").or_else(|| server.strip_prefix("http://")) else {
        return Err("The symbol server's address must start with https:// or http://");
    };
    if host.starts_with(['/', ':', '?', '#']) || host.is_empty() || server.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return Err("This is not the address of a symbol server");
    }
    Ok(())
}

/// Download a PDB into `cache` and return where it is. Only called when the user asks.
/// The error is a plain sentence. Sends nothing but the PDB's name and key.
pub fn download(id: &PdbId, server: &str, cache: &Path, token: &Token) -> Result<PathBuf, String> {
    // Both come from the file being looked at, and end up in a URL and a path.
    if clean(&id.name).as_ref() != Some(&id.name) {
        return Err("The name of the PDB is not a usable file name".into());
    }
    if !(33..=40).contains(&id.key.len()) || !id.key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("The PDB's key is not one a symbol server would know".into());
    }
    usable(server)?;
    let server = server.trim().trim_end_matches('/');
    let secure = server.starts_with("https://");
    let folder = cache.join(&id.name).join(&id.key);
    let target = folder.join(&id.name);
    if open(&target, token).is_ok_and(|d| pdb::key(&d).as_ref() == Ok(&id.key)) {
        return Ok(target);
    }

    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        // Never let a redirect drop encryption.
        .https_only(secure)
        .http_status_as_error(false)
        .user_agent("symbol-client/1.0")
        .max_redirects(8)
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(3 * 3600)))
        .build()
        .into();
    let base = format!("{server}/{}/{}", escape(&id.name), id.key);

    let (part, mut file) = Partial::new(cache)?;
    let mut done = part;
    let sent = if get(&agent, format!("{base}/{}", escape(&id.name)), &mut file, LARGEST, token)? {
        true
    } else if get(&agent, format!("{base}/{}", escape(&packed(&id.name))), &mut file, LARGEST, token)? {
        drop(file);
        let (full, mut out) = Partial::new(cache)?;
        let cabinet = File::open(&done.0).and_then(|f| {
            // SAFETY: a file of our own that nothing else writes to.
            unsafe { memmap2::Mmap::map(&f) }
        });
        let cabinet = cabinet.map_err(|_| "The server sent an empty file")?;
        unpack(&cabinet, &mut out, LARGEST, token).map_err(|e| if token.cancelled() { CANCELLED.into() } else { format!("What the server sent could not be used: {e}") })?;
        drop(cabinet);
        done = full;
        file = out;
        true
    } else {
        false
    };
    if !sent {
        let mut text = vec![];
        if get(&agent, format!("{base}/file.ptr"), &mut text, 4096, token)? {
            let text = String::from_utf8_lossy(&text);
            let text = text.trim().trim_matches('\0');
            return Err(match text.strip_prefix("PATH:") {
                Some(p) => format!("The server does not hold this PDB itself. It says it is at {p}"),
                None => format!("The server does not hold this PDB. It says: {}", text.strip_prefix("MSG:").unwrap_or(text).trim()),
            });
        }
        return Err(format!("The server does not have {} for this build", id.name));
    }

    file.sync_all().ok();
    drop(file);
    let got = File::open(&done.0)
        // SAFETY: as above.
        .and_then(|f| unsafe { memmap2::Mmap::map(&f) })
        .map_err(|_| "it is empty".to_string())
        .and_then(|d| pdb::key(&d))
        .map_err(|e| format!("What the server sent could not be used: {e}"))?;
    if got != id.key {
        return Err(format!("The server sent {} for a different build", id.name));
    }
    if token.cancelled() {
        return Err(CANCELLED.into());
    }
    fs::create_dir_all(&folder).and_then(|_| fs::rename(&done.0, &target)).map_err(|e| format!("{} could not be saved: {e}", id.name))?;
    Ok(target)
}

fn escape(name: &str) -> String {
    name.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-._~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

enum News {
    Size(u64),
    Bytes(Vec<u8>),
    /// Finished: whether the server had it.
    End(Result<bool, String>),
}

/// Fetch `url` into `out`. False if the server does not have it.
///
/// Reading happens on a thread of its own so that cancelling never waits for the network.
fn get(agent: &ureq::Agent, url: String, out: &mut impl Write, limit: u64, token: &Token) -> Result<bool, String> {
    let (tx, rx) = mpsc::sync_channel(16);
    let agent = agent.clone();
    std::thread::spawn(move || {
        let result = receive(&agent, &url, limit, &tx);
        let _ = tx.send(News::End(result));
    });
    let mut size = 0;
    loop {
        if token.cancelled() {
            return Err(CANCELLED.into());
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(News::Size(n)) => token.set_total(n),
            Ok(News::Bytes(b)) => {
                size += b.len() as u64;
                if size > limit {
                    return Err("The server sent far more than a PDB can hold".into());
                }
                token.advance(b.len() as u64);
                out.write_all(&b).map_err(|e| format!("The download could not be saved: {e}"))?;
            }
            Ok(News::End(r)) => return r,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("The download stopped unexpectedly".into()),
        }
    }
}

fn receive(agent: &ureq::Agent, url: &str, limit: u64, tx: &mpsc::SyncSender<News>) -> Result<bool, String> {
    let mut r = agent.get(url).call().map_err(plain)?;
    match r.status().as_u16() {
        200 => {}
        404 | 410 => return Ok(false),
        401 | 403 => return Err("The server refuses to give out this file".into()),
        n => return Err(format!("The server answered with error {n}")),
    }
    let size = r.body().content_length();
    if size.is_some_and(|n| n > limit) {
        return Err("The server offers far more than a PDB can hold".into());
    }
    if let Some(n) = size {
        let _ = tx.send(News::Size(n));
    }
    let mut body = r.body_mut().as_reader();
    let mut got = 0;
    loop {
        let mut buf = vec![0; 1 << 16];
        let n = body.read(&mut buf).map_err(|e| if e.kind() == std::io::ErrorKind::TimedOut { "The server stopped answering".into() } else { "The connection broke off".to_string() })?;
        if n == 0 {
            break;
        }
        got += n as u64;
        buf.truncate(n);
        // Nobody listening means the download was given up.
        if tx.send(News::Bytes(buf)).is_err() {
            return Ok(false);
        }
    }
    if size.is_some_and(|n| n != got) {
        return Err("The connection broke off".into());
    }
    Ok(true)
}

fn plain(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "The server did not answer in time".into(),
        ureq::Error::HostNotFound => "The server cannot be found. Is this computer online?".into(),
        ureq::Error::ConnectionFailed | ureq::Error::Io(_) => "The server cannot be reached".into(),
        ureq::Error::TooManyRedirects => "The server keeps sending us elsewhere".into(),
        ureq::Error::RequireHttpsOnly(_) => "The server wanted to go on without encryption".into(),
        ureq::Error::BadUri(_) => "The symbol server's address is not a valid one".into(),
        ureq::Error::NativeTls(_) => "No secure connection to the server could be made".into(),
        _ => "The server gave an answer that makes no sense".into(),
    }
}
