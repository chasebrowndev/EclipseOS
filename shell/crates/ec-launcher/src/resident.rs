// SPDX-License-Identifier: AGPL-3.0-only
//! The resident launcher's request channel.
//!
//! `ec-launcher --resident` starts hidden and stays up, so the process start,
//! the wgpu adapter and device and the pipeline compile are paid once, off the
//! keypress. Everything that would otherwise spawn a launcher instead writes
//! one line to a unix socket here; the resident shows or hides itself.
//!
//! One socket per Wayland display (`$XDG_RUNTIME_DIR/ec-launcher-<display>.sock`),
//! so a nested compositor under test never talks to the session's launcher.
//! The bar carries a copy of [`socket_path`]'s naming (`ec-hyperion-bar`
//! must not depend on this crate); change one, change the other.
//!
//! No polling: the listener thread blocks in `accept`. A dead resident leaves
//! a stale socket file, which refuses the connection, which is what makes
//! [`request`] return `false` and the caller fall back to spawning a one-shot
//! launcher.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// What a client asks of the resident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Show if hidden, hide if shown: the keybind and the bar's button.
    Toggle,
    /// Show if hidden; a shown launcher stays as it is.
    Show,
}

impl Request {
    fn word(self) -> &'static str {
        match self {
            Request::Toggle => "toggle",
            Request::Show => "show",
        }
    }

    fn parse(line: &str) -> Option<Self> {
        match line.trim() {
            "toggle" => Some(Request::Toggle),
            "show" => Some(Request::Show),
            _ => None,
        }
    }
}

/// Where this session's resident listens; `None` with no runtime directory.
pub fn socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let display = display.rsplit('/').next().unwrap_or("");
    let mut path = PathBuf::from(dir);
    path.push(format!("ec-launcher-{display}.sock"));
    Some(path)
}

/// Ask the resident launcher to act. `true` only when one took the request;
/// anything else (no socket, a stale one, a refusal) is `false` and the
/// caller starts a launcher of its own.
pub fn request(req: Request) -> bool {
    let Some(path) = socket_path() else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    writeln!(stream, "{}", req.word()).is_ok()
}

/// Take the socket. `Ok(None)` when another live resident already owns it
/// (the caller should just leave); a stale file from a dead one is replaced.
pub fn bind() -> std::io::Result<Option<UnixListener>> {
    let Some(path) = socket_path() else {
        return Err(std::io::Error::other("no XDG_RUNTIME_DIR"));
    };
    match UnixListener::bind(&path) {
        Ok(l) => Ok(Some(l)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if UnixStream::connect(&path).is_ok() {
                return Ok(None);
            }
            let _ = std::fs::remove_file(&path);
            UnixListener::bind(&path).map(Some)
        }
        Err(e) => Err(e),
    }
}

/// The bound listener, handed to [`requests`]. A subscription is a plain fn
/// pointer, so the listener travels by static.
static LISTENER: OnceLock<std::sync::Mutex<Option<UnixListener>>> = OnceLock::new();

/// Park the listener for [`requests`] to pick up.
pub fn install(listener: UnixListener) {
    let slot = LISTENER.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut slot) = slot.lock() {
        *slot = Some(listener);
    }
}

/// Requests as they arrive. Runs a thread blocked in `accept`; nothing wakes
/// while the launcher is hidden and nobody has asked.
pub fn requests() -> impl iced::futures::Stream<Item = Request> {
    iced::stream::channel(4, async move |sender| {
        let listener = LISTENER
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|mut slot| slot.take());
        let Some(listener) = listener else {
            return;
        };
        std::thread::spawn(move || {
            use iced::futures::{executor::block_on, SinkExt};
            let mut sender = sender;
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                // A client that connects and says nothing must not wedge the
                // listener.
                let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                let mut line = String::new();
                if BufReader::new(stream).read_line(&mut line).is_err() {
                    continue;
                }
                if let Some(req) = Request::parse(&line) {
                    if block_on(sender.send(req)).is_err() {
                        return;
                    }
                }
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_through_its_word() {
        for r in [Request::Toggle, Request::Show] {
            assert_eq!(Request::parse(r.word()), Some(r));
        }
        assert_eq!(Request::parse("toggle\n"), Some(Request::Toggle));
        assert_eq!(Request::parse("quit"), None);
        assert_eq!(Request::parse(""), None);
    }
}
