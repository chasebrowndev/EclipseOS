// SPDX-License-Identifier: AGPL-3.0-only
//! Where the gateway keeps its state, the master-password verifier and the failure limiter
//! (ADR 0133).
//!
//! The master password is a dedicated secret, never the login password. Only an Argon2id
//! verifier is stored, in a `0600` file; the password itself is held in zeroizing memory
//! just long enough to compare and is never logged. The verifier is not the password and
//! cannot recover it.

use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD as B64;
use zeroize::Zeroizing;

/// Failures allowed within [`FAIL_WINDOW`] before the limiter locks everything out; the
/// shape of `ec-brokerd`'s TOTP limiter (three tries per five minutes).
pub(crate) const MAX_FAILS: usize = 3;
pub(crate) const FAIL_WINDOW: Duration = Duration::from_secs(300);
/// A password shorter than this is refused at `passwd` time.
pub(crate) const MIN_LEN: usize = 8;

/// `$XDG_STATE_HOME/eclipse/remote-shell`, or `~/.local/state/...`.
pub(crate) fn state_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".local/state"),
    };
    Some(base.join("eclipse/remote-shell"))
}

/// `$XDG_RUNTIME_DIR/eclipse`, the directory of the gateway's socket.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("eclipse"))
}

/// Create `dir` (and parents) as `0700`.
pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Write `bytes` to `path` as `0600`, replacing it atomically.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn kdf(m_kib: u32, t: u32, p: u32) -> Argon2<'static> {
    // Parameters are validated by construction; a bad stored value fails verification.
    let params = Params::new(m_kib, t, p, Some(32)).unwrap_or_default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// The cost of a new verifier: 19 MiB, two passes, one lane (the OWASP floor for Argon2id).
const COST: (u32, u32, u32) = (19 * 1024, 2, 1);

/// `argon2id <m> <t> <p> <salt-b64> <hash-b64>`, one line.
pub(crate) fn make_verifier(password: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| format!("no entropy: {e}"))?;
    let (m, t, p) = COST;
    let mut out = Zeroizing::new([0u8; 32]);
    kdf(m, t, p)
        .hash_password_into(password.as_bytes(), &salt, &mut *out)
        .map_err(|e| format!("hashing failed: {e}"))?;
    Ok(format!(
        "argon2id {m} {t} {p} {} {}\n",
        B64.encode(salt),
        B64.encode(*out)
    ))
}

/// Constant-time comparison.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Whether `password` matches the stored `verifier` line. A malformed verifier never matches.
pub(crate) fn check_verifier(verifier: &str, password: &str) -> bool {
    let f: Vec<&str> = verifier.split_whitespace().collect();
    let [alg, m, t, p, salt, hash] = f[..] else {
        return false;
    };
    if alg != "argon2id" {
        return false;
    }
    let (Ok(m), Ok(t), Ok(p)) = (m.parse::<u32>(), t.parse::<u32>(), p.parse::<u32>()) else {
        return false;
    };
    // Refuse absurd stored costs: this file is ours, but a corrupt one must not hang us.
    if !(8..=1 << 20).contains(&m) || !(1..=16).contains(&t) || !(1..=16).contains(&p) {
        return false;
    }
    let (Ok(salt), Ok(want)) = (B64.decode(salt), B64.decode(hash)) else {
        return false;
    };
    if salt.len() < 8 || want.len() != 32 {
        return false;
    }
    let mut got = Zeroizing::new([0u8; 32]);
    if kdf(m, t, p)
        .hash_password_into(password.as_bytes(), &salt, &mut *got)
        .is_err()
    {
        return false;
    }
    same(&*got, &want)
}

/// Failed-attempt limiter: [`MAX_FAILS`] failures within [`FAIL_WINDOW`] lock out every
/// attempt until the oldest of them is older than the window. Global, not per address:
/// everything arrives from the same loopback or socket peer.
#[derive(Debug, Default)]
pub(crate) struct Limiter {
    fails: Vec<Instant>,
}

impl Limiter {
    fn prune(&mut self, now: Instant) {
        self.fails
            .retain(|t| now.saturating_duration_since(*t) < FAIL_WINDOW);
    }

    /// How long until an attempt is allowed again; `None` when one is allowed now.
    pub(crate) fn locked_for(&mut self, now: Instant) -> Option<Duration> {
        self.prune(now);
        if self.fails.len() < MAX_FAILS {
            return None;
        }
        let oldest = *self.fails.first()?;
        Some(FAIL_WINDOW.saturating_sub(now.saturating_duration_since(oldest)))
    }

    pub(crate) fn record_failure(&mut self, now: Instant) {
        self.prune(now);
        self.fails.push(now);
    }

    pub(crate) fn record_success(&mut self) {
        self.fails.clear();
    }
}

/// The verifier file.
pub(crate) fn password_path() -> Option<PathBuf> {
    Some(state_dir()?.join("password"))
}

/// The allowlist: one Tailscale login per line (`#` comments).
pub(crate) fn allow_path() -> Option<PathBuf> {
    Some(state_dir()?.join("allow"))
}

pub(crate) fn read_allow(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verifier_matches_only_its_password() {
        let v = make_verifier("correct horse battery").unwrap();
        assert!(v.starts_with("argon2id "));
        assert!(check_verifier(&v, "correct horse battery"));
        assert!(!check_verifier(&v, "correct horse batter"));
        assert!(!check_verifier(&v, ""));
        // The password is not in the file.
        assert!(!v.contains("correct"));
    }

    #[test]
    fn two_verifiers_of_one_password_differ() {
        let a = make_verifier("same password").unwrap();
        let b = make_verifier("same password").unwrap();
        assert_ne!(a, b, "the salt is random");
    }

    #[test]
    fn a_malformed_or_hostile_verifier_never_matches() {
        for bad in [
            "",
            "argon2id",
            "argon2i 19456 2 1 AAAAAAAAAAAAAAAAAAAAAA AAAA",
            "argon2id x 2 1 AAAAAAAAAAAAAAAAAAAAAA AAAA",
            // A cost that would take the machine down.
            "argon2id 4294967295 255 255 AAAAAAAAAAAAAAAAAAAAAA AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "argon2id 19456 2 1 !!! !!!",
        ] {
            assert!(!check_verifier(bad, "anything"), "{bad:?}");
        }
    }

    #[test]
    fn the_limiter_locks_after_three_failures_and_frees_after_the_window() {
        let t = Instant::now();
        let mut l = Limiter::default();
        assert_eq!(l.locked_for(t), None);
        l.record_failure(t);
        l.record_failure(t + Duration::from_secs(10));
        assert_eq!(l.locked_for(t + Duration::from_secs(11)), None);
        l.record_failure(t + Duration::from_secs(20));
        let wait = l.locked_for(t + Duration::from_secs(21)).unwrap();
        assert!(wait > Duration::from_secs(270) && wait <= FAIL_WINDOW);
        // The first failure ages out of the window: one attempt is allowed again.
        assert_eq!(l.locked_for(t + Duration::from_secs(301)), None);
    }

    #[test]
    fn a_success_clears_the_failures() {
        let t = Instant::now();
        let mut l = Limiter::default();
        l.record_failure(t);
        l.record_failure(t);
        l.record_success();
        l.record_failure(t);
        assert_eq!(l.locked_for(t), None);
    }

    #[test]
    fn the_allowlist_ignores_comments_and_blanks() {
        let dir = std::env::temp_dir().join(format!("gwallow{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("allow");
        std::fs::write(
            &f,
            "# me\nchase@example.com  # phone\n\n  friend@example.com\n",
        )
        .unwrap();
        assert_eq!(read_allow(&f), ["chase@example.com", "friend@example.com"]);
        assert!(read_allow(&dir.join("nope")).is_empty(), "missing = nobody");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
