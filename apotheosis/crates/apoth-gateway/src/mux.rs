// SPDX-License-Identifier: AGPL-3.0-only
//! The gateway as a client of the session daemon's attach socket (T-21 §3, ADR 0133).
//! Everything it can do to a session is a `ViewMsg`; what it may do is decided by the
//! server (lease, shared session, peer executable), never here.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use apoth_proto::mux::{Decoded, MUX_MAJOR, MUX_MINOR, RecordDecoder, ServerMsg, ViewMsg};

/// Session names, as the server accepts them: 1-64 of `A-Z a-z 0-9 . _ -`.
pub(crate) fn valid_session(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("apotheosis"))
}

pub(crate) fn socket(session: &str) -> Option<PathBuf> {
    valid_session(session).then(|| dir().map(|d| d.join(format!("server-{session}.sock"))))?
}

/// Every session that has a socket (live or stale; a connect tells).
pub(crate) fn sessions() -> Vec<String> {
    let Some(d) = dir() else { return Vec::new() };
    let mut v: Vec<String> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let s = n.strip_prefix("server-")?.strip_suffix(".sock")?;
            valid_session(s).then(|| s.to_owned())
        })
        .collect();
    v.sort();
    v
}

/// A lease record: the session is shared, and seconds left (0 = locked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lease {
    pub(crate) shared: bool,
    pub(crate) remaining_s: u32,
}

pub(crate) struct Conn {
    pub(crate) stream: UnixStream,
    dec: RecordDecoder,
    q: VecDeque<ServerMsg>,
}

impl Conn {
    /// Connect and say hello. The `Welcome` is returned to the caller, which a relay forwards
    /// to the page as its first record.
    pub(crate) fn open(session: &str) -> Result<(Conn, Vec<u8>), String> {
        let path = socket(session).ok_or("bad session name")?;
        let stream =
            UnixStream::connect(&path).map_err(|e| format!("no session {session}: {e}"))?;
        stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| e.to_string())?;
        let mut c = Conn {
            stream,
            dec: RecordDecoder::new(),
            q: VecDeque::new(),
        };
        c.send(&ViewMsg::Hello {
            major: MUX_MAJOR,
            minor: MUX_MINOR,
            caps: Vec::new(),
            client: "ec-remote-gateway".into(),
        })?;
        let welcome = c.wait(Duration::from_secs(5), |m| {
            matches!(m, ServerMsg::Welcome { .. } | ServerMsg::Refused { .. })
        })?;
        match welcome {
            ServerMsg::Refused { reason } => Err(reason),
            w => {
                let rec = w.encode();
                Ok((c, rec))
            }
        }
    }

    pub(crate) fn send(&mut self, m: &ViewMsg) -> Result<(), String> {
        self.stream
            .write_all(&m.encode())
            .map_err(|e| format!("write failed: {e}"))
    }

    fn pump(&mut self) -> Result<(), String> {
        let mut buf = [0u8; 16 * 1024];
        match self.stream.read(&mut buf) {
            Ok(0) => return Err("the session closed the connection".to_owned()),
            Ok(n) => self.dec.feed(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(format!("read failed: {e}")),
        }
        while let Some(r) = self.dec.next_record() {
            match r.map(ServerMsg::decode) {
                Ok(Ok(Decoded::Msg(m))) => self.q.push_back(m),
                Ok(Ok(Decoded::Skipped(_))) => {}
                _ => return Err("bad record from the session".to_owned()),
            }
        }
        Ok(())
    }

    /// The next message satisfying `f` within `within`; earlier ones are dropped.
    pub(crate) fn wait(
        &mut self,
        within: Duration,
        f: impl Fn(&ServerMsg) -> bool,
    ) -> Result<ServerMsg, String> {
        let t0 = Instant::now();
        loop {
            while let Some(m) = self.q.pop_front() {
                if f(&m) {
                    return Ok(m);
                }
            }
            if t0.elapsed() >= within {
                return Err("timed out waiting for the session".to_owned());
            }
            self.pump()?;
        }
    }

    /// Send a lease request and read the answer. `Err` carries the server's reason.
    pub(crate) fn lease_call(&mut self, m: &ViewMsg) -> Result<Lease, String> {
        self.send(m)?;
        let mut denied = None;
        loop {
            match self.wait(Duration::from_secs(5), |m| {
                matches!(m, ServerMsg::Lease { .. } | ServerMsg::LeaseDenied { .. })
            })? {
                ServerMsg::LeaseDenied { reason } => denied = Some(reason),
                ServerMsg::Lease {
                    shared,
                    remaining_s,
                } => {
                    // A denial arrives before the lease record that follows it.
                    return match denied {
                        Some(r) => Err(r),
                        None => Ok(Lease {
                            shared,
                            remaining_s,
                        }),
                    };
                }
                _ => {}
            }
        }
    }
}

/// One-shot: connect to `session`, send `m`, return the lease answer.
pub(crate) fn lease_once(session: &str, m: &ViewMsg) -> Result<Lease, String> {
    let (mut c, _) = Conn::open(session)?;
    c.lease_call(m)
}

/// Every live session's lease state.
pub(crate) fn statuses() -> Vec<(String, Lease)> {
    sessions()
        .into_iter()
        .filter_map(|s| {
            let l = lease_once(&s, &ViewMsg::LeaseStatus).ok()?;
            Some((s, l))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names_follow_the_servers_rule() {
        assert!(valid_session("default"));
        assert!(valid_session("a.b_c-9"));
        assert!(!valid_session(""));
        assert!(!valid_session("../x"));
        assert!(!valid_session("a b"));
        assert!(!valid_session(&"x".repeat(65)));
    }
}
