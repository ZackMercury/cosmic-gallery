//! PIN for censored files: validation, salted hashing, and checking an entry.
//! The PIN is never stored, only a salted SHA-256 digest.

use crate::config::PinRecord;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

pub const MIN_LEN: usize = 4;
pub const MAX_LEN: usize = 12;

/// What the PIN dialog is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unlock {
    /// Open a censored file in its viewer.
    Open(PathBuf),
    /// Open a censored file with an app the user picks.
    OpenWith(PathBuf),
    /// Copy a censored file to the clipboard.
    Copy { path: PathBuf, chat: bool },
    /// Remove the censored flag from a file.
    Uncensor(PathBuf),
    /// Open the Censored tab.
    Tab,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// First PIN, entered twice.
    SetNew,
    /// Change PIN: the current PIN comes first.
    ChangeVerify,
    /// Change PIN: the new PIN, entered twice.
    ChangeNew,
    /// A censored file's action needs the PIN.
    Unlock(Unlock),
}

/// The open PIN dialog. `entry` and `confirm` are cleared after a wrong PIN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub step: Step,
    pub entry: String,
    pub confirm: String,
    pub error: Option<String>,
}

impl Dialog {
    pub fn new(step: Step) -> Self {
        Self {
            step,
            entry: String::new(),
            confirm: String::new(),
            error: None,
        }
    }
}

/// Keeps digits only, up to the maximum length, so the field can't hold other text.
pub fn digits_only(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_digit())
        .take(MAX_LEN)
        .collect()
}

/// Digits only, within the length limits.
pub fn is_valid(pin: &str) -> bool {
    (MIN_LEN..=MAX_LEN).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(salt: &str, pin: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(b":");
    h.update(pin.as_bytes());
    hex(&h.finalize())
}

/// A new record for `pin`, with a random salt from the kernel's entropy source.
pub fn make_record(pin: &str) -> PinRecord {
    let mut raw = [0u8; 16];
    let random = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut raw));
    if random.is_err() {
        // Unreachable on Linux; a time-based salt is still better than a fixed one.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        raw.copy_from_slice(&t.to_le_bytes()[..8].repeat(2));
    }
    let salt = hex(&raw);
    let hash = digest(&salt, pin);
    PinRecord { salt, hash }
}

/// True when `pin` matches the stored record.
pub fn verify(record: &PinRecord, pin: &str) -> bool {
    digest(&record.salt, pin) == record.hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_digits_and_length() {
        assert!(is_valid("1234"));
        assert!(is_valid("123456789012"));
        assert!(!is_valid("123"));
        assert!(!is_valid("1234567890123"));
        assert!(!is_valid("12a4"));
        assert!(!is_valid(""));
    }

    #[test]
    fn record_verifies_only_the_right_pin() {
        let record = make_record("4821");
        assert!(verify(&record, "4821"));
        assert!(!verify(&record, "4822"));
        assert!(!verify(&record, ""));
        assert!(!record.hash.contains("4821"));
    }

    #[test]
    fn salts_differ_between_records() {
        assert_ne!(make_record("1111").salt, make_record("1111").salt);
    }
}
