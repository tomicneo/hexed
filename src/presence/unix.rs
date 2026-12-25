//! Unix sockets.
use std::{
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

unsafe extern "C" {
    safe fn getuid() -> u32;
}

/// Where Discord listens: the runtime or temporary folder, or where Flatpak and Snap put theirs.
/// Every further client running at the same time takes the next number.
pub fn places(var: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].into_iter().filter_map(var).filter(|p| p.is_absolute()).collect();
    dirs.push("/tmp".into());
    let mut seen = vec![];
    dirs.retain(|d| !seen.contains(d) && { seen.push(d.clone()); true });
    let folders: Vec<PathBuf> = dirs.iter().flat_map(|d| ["", "app/com.discordapp.Discord", "snap.discord"].map(|s| d.join(s))).collect();
    folders.iter().flat_map(|d| (0..10).map(|i| d.join(format!("discord-ipc-{i}")))).collect()
}

pub struct Pipe(UnixStream);

impl Pipe {
    pub fn open(path: &Path) -> io::Result<Self> {
        // Anyone can put a socket in /tmp. Only the user's own is Discord.
        if std::fs::metadata(path)?.uid() != getuid() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self(UnixStream::connect(path)?))
    }

    /// Wait for some bytes, or for `shut`.
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match (&self.0).read(buf) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                r => return r,
            }
        }
    }

    pub fn write(&self, mut data: &[u8], limit: Duration) -> io::Result<()> {
        let end = Instant::now() + limit;
        while !data.is_empty() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.0.set_write_timeout(Some(left))?;
            match (&self.0).write(data) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => data = &data[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn shut(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}
