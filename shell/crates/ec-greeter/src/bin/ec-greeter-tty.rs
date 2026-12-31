// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-greeter-tty --reason greeter|kiosk`: the last-resort text login greetd
//! runs when the glass greeter or the kiosk compositor failed (ADR 0126,
//! amendment 2026-12-15). **TCB.** The conversation is `ec_greeter::tty`; this
//! is the terminal and the socket. Nothing the user types is logged.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;

use ec_greeter::tty::{apology, login, Console, Reason, Session};
use ec_greeter::{Settings, MAX_SETTINGS, SETTINGS_FILE, STATE_DIR};
use ec_theme::DARK_SEEDS;

const SESSION: &str = "/usr/bin/abyss-session";
const SESSION_PREVIOUS: &str = "/usr/bin/abyss-session-previous";
/// The longest line taken from the keyboard.
const MAX_LINE: usize = 1024;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let reason = match (args.next().as_deref(), args.next()) {
        (Some("--reason"), Some(name)) => Reason::from_name(&name),
        _ => None,
    };
    let Some(reason) = reason else {
        let _ = writeln!(io::stderr(), "usage: ec-greeter-tty --reason greeter|kiosk");
        return ExitCode::from(2);
    };
    let Some(sock) = std::env::var_os("GREETD_SOCK") else {
        let _ = writeln!(
            io::stderr(),
            "ec-greeter-tty: GREETD_SOCK is not set; run this under greetd"
        );
        return ExitCode::FAILURE;
    };
    let mut greetd = match UnixStream::connect(&sock) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(io::stderr(), "ec-greeter-tty: greetd socket: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut con = Terminal::open(accent());
    con.clear();
    con.gold(&apology(reason));
    con.say("");
    match login(&mut con, &mut greetd, &sessions()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            let _ = writeln!(io::stderr(), "ec-greeter-tty: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What can be started: the session, and the build kept from before the last
/// update when there is one, which is what a broken compositor wants.
fn sessions() -> Vec<Session> {
    let mut out = vec![Session {
        name: "Abyss".into(),
        cmd: vec![SESSION.into()],
    }];
    if Path::new(SESSION_PREVIOUS).is_file() {
        out.push(Session {
            name: "Abyss (previous build)".into(),
            cmd: vec![SESSION_PREVIOUS.into()],
        });
    }
    out
}

/// The login screen's accent: the one the machine chose, else the shipped
/// one. Never a literal here, so a user's accent follows into the fallback.
fn accent() -> (u8, u8, u8) {
    let chosen = read_capped(&Path::new(STATE_DIR).join(SETTINGS_FILE))
        .and_then(|t| Settings::parse(&t).ok())
        .and_then(|s| s.theme)
        .map(|t| t.accent);
    let [r, g, b, _] = match chosen {
        Some(hex) => ec_theme::Rgba::rgb(hex).0,
        None => DARK_SEEDS.accent.0,
    };
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    (byte(r), byte(g), byte(b))
}

/// The settings file if it is a plain file no larger than [`MAX_SETTINGS`]; a
/// link or a device is not followed.
fn read_capped(path: &Path) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_SETTINGS)
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
}

/// The user's terminal: `/dev/tty` if the greeter has one, else its stdio.
struct Terminal {
    input: File,
    output: File,
    colour: Option<(u8, u8, u8)>,
}

impl Terminal {
    fn open(accent: (u8, u8, u8)) -> Terminal {
        let tty = OpenOptions::new().read(true).write(true).open("/dev/tty");
        let (input, output) = match tty.and_then(|t| t.try_clone().map(|c| (t, c))) {
            Ok(pair) => pair,
            // SAFETY: duplicating fds 0 and 1, which stay open for the process.
            Err(_) => unsafe {
                use std::os::fd::FromRawFd;
                (File::from_raw_fd(libc::dup(0)), File::from_raw_fd(libc::dup(1)))
            },
        };
        let plain =
            std::env::var_os("NO_COLOR").is_some() || std::env::var("TERM").is_ok_and(|t| t == "dumb");
        Terminal {
            input,
            output,
            colour: (!plain).then_some(accent),
        }
    }

    fn clear(&mut self) {
        let _ = self.output.write_all(b"\x1b[2J\x1b[H");
    }

    fn gold(&mut self, text: &str) {
        let line = match self.colour {
            Some((r, g, b)) => format!("\x1b[38;2;{r};{g};{b}m{text}\x1b[0m\n"),
            None => format!("{text}\n"),
        };
        let _ = self.output.write_all(line.as_bytes());
    }

    /// One line from the keyboard, at most [`MAX_LINE`] bytes. `None` at end of
    /// input.
    fn read_line(&mut self) -> io::Result<Option<String>> {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            if self.input.read(&mut byte)? == 0 {
                return Ok(None);
            }
            match byte[0] {
                b'\n' | b'\r' => break,
                0x04 if line.is_empty() => return Ok(None),
                0x7f | 0x08 => {
                    line.pop();
                }
                b if line.len() < MAX_LINE => line.push(b),
                _ => {}
            }
        }
        let text = String::from_utf8_lossy(&line).into_owned();
        line.fill(0);
        Ok(Some(text))
    }
}

impl Console for Terminal {
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.output, "{text}");
    }

    fn ask(&mut self, prompt: &str, echo: bool) -> io::Result<Option<String>> {
        match self.colour {
            Some((r, g, b)) => write!(self.output, "\x1b[38;2;{r};{g};{b}m{prompt}\x1b[0m")?,
            None => write!(self.output, "{prompt}")?,
        }
        self.output.flush()?;
        if echo {
            // Raw mode is off, so the terminal echoes and edits the line itself.
            return self.read_line();
        }
        let fd = self.input.as_raw_fd();
        // SAFETY: `termios` is plain data and `fd` is a terminal we hold open.
        let saved = unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            (libc::tcgetattr(fd, &mut t) == 0).then_some(t)
        };
        if let Some(mut quiet) = saved {
            quiet.c_lflag &= !libc::ECHO;
            // SAFETY: as above.
            unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &quiet) };
        }
        let line = self.read_line();
        if let Some(t) = saved {
            // SAFETY: restoring what tcgetattr returned.
            unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &t) };
        }
        let _ = writeln!(self.output);
        line
    }
}
