//! Keys. On the disk only this user on this computer can read them, and they never show up in what is printed.
use serde::{Deserialize, Serialize};
use std::fmt;

/// A key as it is kept: sealed by Windows, or the name of an environment variable that has it.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Secret(String);

/// Never says what it is.
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "no key" } else { "a key" })
    }
}

impl Secret {
    /// `$NAME` stands for an environment variable. `None`: it cannot be kept safely here.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        Some(match text.strip_prefix('$') {
            _ if text.is_empty() => Self::default(),
            Some(_) => Self(text.into()),
            None => Self(format!("sealed:{}", hex(&sys::seal(text.as_bytes())?))),
        })
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The environment variable it comes from.
    pub fn variable(&self) -> Option<&str> {
        self.0.strip_prefix('$')
    }
    /// The key itself, for the one place that sends it.
    pub(super) fn open(&self) -> Result<Option<String>, String> {
        if let Some(name) = self.variable() {
            return std::env::var(name).ok().filter(|k| !k.trim().is_empty()).map(|k| Some(k.trim().to_string())).ok_or(format!("The environment variable {name} for the key is not set"));
        }
        let Some(sealed) = self.0.strip_prefix("sealed:") else { return Ok(None) };
        let open = || String::from_utf8(sys::open(&unhex(sealed)?)?).ok();
        open().map(Some).ok_or("The key can only be read by the user who typed it, on the same computer. Type it again".into())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    s.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok().filter(|c| c.len() == 2)?, 16).ok()).collect()
}

/// 128 bits nobody can guess, for one conversation with a program on this computer.
pub fn token() -> Option<String> {
    let mut b = [0; 16];
    sys::random(&mut b).then(|| hex(&b))
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
    };

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
    }

    fn take(ok: i32, out: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        // SAFETY: Windows allocated this many bytes for us and leaves it to us to free them.
        unsafe {
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData.cast());
            Some(v)
        }
    }

    pub fn seal(b: &[u8]) -> Option<Vec<u8>> {
        let mut out = blob(&[]);
        out.pbData = std::ptr::null_mut();
        // SAFETY: the input is only read, and `out` is ours.
        let ok = unsafe { CryptProtectData(&blob(b), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        take(ok, out)
    }

    pub fn open(b: &[u8]) -> Option<Vec<u8>> {
        let mut out = blob(&[]);
        out.pbData = std::ptr::null_mut();
        // SAFETY: as above.
        let ok = unsafe { CryptUnprotectData(&blob(b), std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        take(ok, out)
    }

    pub fn random(b: &mut [u8]) -> bool {
        // SAFETY: the buffer is as long as it says.
        unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) == 0 }
    }
}

/// Elsewhere there is nothing that seals a key for one user, so only environment variables are kept.
#[cfg(not(windows))]
mod sys {
    pub fn seal(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn open(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn random(b: &mut [u8]) -> bool {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b)).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn a_key_is_sealed_and_never_printed() {
        let s = Secret::new(" sk-test-123 ").unwrap();
        assert_eq!(s.open().unwrap().as_deref(), Some("sk-test-123"));
        let kept = serde_json::to_string(&s).unwrap();
        assert!(!kept.contains("sk-test") && !format!("{s:?}").contains("sk-"));
        let again: Secret = serde_json::from_str(&kept).unwrap();
        assert_eq!(again.open().unwrap().as_deref(), Some("sk-test-123"));
        // From another user or computer, or broken.
        assert!(Secret("sealed:00ff".into()).open().is_err());
        assert!(Secret("sealed:0ü".into()).open().is_err());
    }

    #[test]
    fn a_key_can_stay_in_the_environment() {
        assert_eq!(Secret::new("").unwrap().open(), Ok(None));
        let s = Secret::new("$HEXED_NO_SUCH_KEY").unwrap();
        assert_eq!(s.variable(), Some("HEXED_NO_SUCH_KEY"));
        assert!(s.open().unwrap_err().contains("HEXED_NO_SUCH_KEY"));
        assert_ne!(token().unwrap(), token().unwrap());
    }
}
