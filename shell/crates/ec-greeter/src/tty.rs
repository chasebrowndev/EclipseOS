// SPDX-License-Identifier: AGPL-3.0-only
//! The last-resort login: a text client of greetd for when the glass greeter
//! or the kiosk compositor under it failed to start (ADR 0126, amendment
//! 2026-12-15). **TCB.** It handles a password, so nothing typed is ever
//! logged, echoed (secrets) or kept past the request that carries it.
//!
//! The terminal and the greetd socket are behind [`Console`] and a plain
//! `Read + Write` stream, so the whole conversation is tested against a fake
//! greetd. The binary, `ec-greeter-tty`, supplies the real ones.
//!
//! greetd's wire format: a native-endian `u32` length, then that many bytes of
//! JSON, both ways. Only the four requests and three replies used here exist.

use std::io::{self, Read, Write};

use serde_json::{json, Value};

/// The largest reply taken from the socket. greetd's own are a few hundred bytes.
const MAX_REPLY: usize = 1 << 16;

/// Which half of the graphical login failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// `ec-greeter-ui` was missing, could not start or died.
    Greeter,
    /// The kiosk compositor under it did not run.
    Kiosk,
}

impl Reason {
    pub fn from_name(name: &str) -> Option<Reason> {
        match name {
            "greeter" => Some(Reason::Greeter),
            "kiosk" => Some(Reason::Kiosk),
            _ => None,
        }
    }

    fn blame(self) -> &'static str {
        match self {
            Reason::Greeter => "ec-greeter",
            Reason::Kiosk => "the abyss kiosk",
        }
    }
}

/// What the user is told first.
pub fn apology(reason: Reason) -> String {
    format!(
        "I'm sorry! Seems like {} failed to initialize properly! You'll have to use this TUI. \
         Please submit a bug report, I do appreciate it!",
        reason.blame()
    )
}

/// The user's terminal. `ask` returns `None` at end of input (Ctrl-D).
pub trait Console {
    /// An aside: the apology, a status, a message from PAM.
    fn say(&mut self, text: &str);
    /// A prompt that wants a line back. `echo` off is a secret.
    fn ask(&mut self, prompt: &str, echo: bool) -> io::Result<Option<String>>;
}

/// A session the user may start. `cmd` is the argv greetd runs after login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub cmd: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Success,
    Error,
    Auth {
        secret: bool,
        info_only: bool,
        message: String,
    },
}

fn send(stream: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut body = serde_json::to_vec(value).map_err(io::Error::other)?;
    let len = u32::try_from(body.len()).map_err(|_| io::Error::other("request too long"))?;
    let result = stream
        .write_all(&len.to_ne_bytes())
        .and_then(|()| stream.write_all(&body))
        .and_then(|()| stream.flush());
    // The body may carry a password: do not leave it behind in memory we own.
    body.fill(0);
    result
}

fn recv(stream: &mut impl Read) -> io::Result<Reply> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_ne_bytes(len) as usize;
    if len > MAX_REPLY {
        return Err(io::Error::other("greetd reply too long"));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    let v: Value = serde_json::from_slice(&body).map_err(io::Error::other)?;
    match v.get("type").and_then(Value::as_str) {
        Some("success") => Ok(Reply::Success),
        Some("error") => Ok(Reply::Error),
        Some("auth_message") => {
            let kind = v.get("auth_message_type").and_then(Value::as_str).unwrap_or("");
            let message = v
                .get("auth_message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            Ok(Reply::Auth {
                secret: kind == "secret",
                info_only: matches!(kind, "info" | "error"),
                message,
            })
        }
        _ => Err(io::Error::other("unknown greetd reply")),
    }
}

/// Run the conversation until a session has started (`Ok(true)`), the user
/// gave up with end of input (`Ok(false)`) or the socket failed. A wrong
/// password starts over at the user name.
pub fn login<C: Console, S: Read + Write>(
    con: &mut C,
    greetd: &mut S,
    sessions: &[Session],
) -> io::Result<bool> {
    'again: loop {
        let Some(user) = con.ask("Username: ", true)? else {
            return Ok(false);
        };
        let user = user.trim();
        if user.is_empty() {
            continue;
        }
        send(greetd, &json!({ "type": "create_session", "username": user }))?;
        let mut reply = recv(greetd)?;
        loop {
            match reply {
                Reply::Auth {
                    secret,
                    info_only,
                    message,
                } => {
                    let response = if info_only {
                        con.say(&message);
                        None
                    } else {
                        match con.ask(&message, !secret)? {
                            Some(r) => Some(r),
                            None => {
                                send(greetd, &json!({ "type": "cancel_session" }))?;
                                recv(greetd)?;
                                return Ok(false);
                            }
                        }
                    };
                    send(
                        greetd,
                        &json!({ "type": "post_auth_message_response", "response": response }),
                    )?;
                    reply = recv(greetd)?;
                }
                Reply::Success => {
                    let cmd = choose(con, sessions)?;
                    send(greetd, &json!({ "type": "start_session", "cmd": cmd, "env": [] }))?;
                    match recv(greetd)? {
                        Reply::Success => return Ok(true),
                        _ => {
                            con.say("That session would not start. Try again.");
                            continue 'again;
                        }
                    }
                }
                Reply::Error => {
                    con.say("That did not work. Try again.");
                    send(greetd, &json!({ "type": "cancel_session" }))?;
                    recv(greetd)?;
                    continue 'again;
                }
            }
        }
    }
}

/// The argv to start: the only session, or the one the user numbers.
fn choose<C: Console>(con: &mut C, sessions: &[Session]) -> io::Result<Vec<String>> {
    match sessions {
        [] => Ok(Vec::new()),
        [only] => Ok(only.cmd.clone()),
        many => {
            for (i, s) in many.iter().enumerate() {
                con.say(&format!("  {}) {}", i + 1, s.name));
            }
            let picked = con
                .ask(&format!("Session [1-{}, Enter for 1]: ", many.len()), true)?
                .and_then(|t| t.trim().parse::<usize>().ok())
                .filter(|n| (1..=many.len()).contains(n))
                .unwrap_or(1);
            Ok(many[picked - 1].cmd.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A scripted terminal.
    #[derive(Default)]
    struct Fake {
        said: Vec<String>,
        asked: Vec<(String, bool)>,
        answers: VecDeque<Option<String>>,
    }

    impl Console for Fake {
        fn say(&mut self, text: &str) {
            self.said.push(text.to_owned());
        }
        fn ask(&mut self, prompt: &str, echo: bool) -> io::Result<Option<String>> {
            self.asked.push((prompt.to_owned(), echo));
            Ok(self.answers.pop_front().flatten())
        }
    }

    fn answers(list: &[&str]) -> VecDeque<Option<String>> {
        list.iter().map(|s| Some((*s).to_owned())).collect()
    }

    /// A greetd that plays back canned replies and records what it was sent.
    struct Greetd {
        replies: Vec<u8>,
        at: usize,
        sent: Vec<u8>,
    }

    impl Greetd {
        fn new(replies: &[Value]) -> Greetd {
            let mut bytes = Vec::new();
            for r in replies {
                let body = serde_json::to_vec(r).unwrap();
                bytes.extend((body.len() as u32).to_ne_bytes());
                bytes.extend(body);
            }
            Greetd {
                replies: bytes,
                at: 0,
                sent: Vec::new(),
            }
        }

        /// The requests received, in order.
        fn requests(&self) -> Vec<Value> {
            let (mut at, mut out) = (0, Vec::new());
            while at < self.sent.len() {
                let len = u32::from_ne_bytes(self.sent[at..at + 4].try_into().unwrap()) as usize;
                out.push(serde_json::from_slice(&self.sent[at + 4..at + 4 + len]).unwrap());
                at += 4 + len;
            }
            out
        }
    }

    impl Read for Greetd {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.replies.len() - self.at);
            buf[..n].copy_from_slice(&self.replies[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    impl Write for Greetd {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn secret(msg: &str) -> Value {
        json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": msg })
    }

    fn abyss() -> Session {
        Session {
            name: "Abyss".into(),
            cmd: vec!["/usr/bin/abyss-session".into()],
        }
    }

    #[test]
    fn the_apology_names_what_failed() {
        assert!(apology(Reason::Greeter)
            .starts_with("I'm sorry! Seems like ec-greeter failed to initialize properly!"));
        assert!(apology(Reason::Kiosk).contains("the abyss kiosk failed to initialize properly!"));
        assert!(apology(Reason::Kiosk).ends_with("Please submit a bug report, I do appreciate it!"));
        assert_eq!(Reason::from_name("greeter"), Some(Reason::Greeter));
        assert_eq!(Reason::from_name("kiosk"), Some(Reason::Kiosk));
        assert_eq!(Reason::from_name("x"), None);
    }

    #[test]
    fn a_good_login_asks_for_the_secret_without_echo_and_starts_the_session() {
        let mut con = Fake {
            answers: answers(&["ada", "hunter2"]),
            ..Fake::default()
        };
        let mut g = Greetd::new(&[
            secret("Password: "),
            json!({ "type": "success" }),
            json!({ "type": "success" }),
        ]);
        assert!(login(&mut con, &mut g, &[abyss()]).unwrap());
        assert_eq!(
            con.asked,
            vec![("Username: ".into(), true), ("Password: ".into(), false)]
        );
        let sent = g.requests();
        assert_eq!(sent[0], json!({ "type": "create_session", "username": "ada" }));
        assert_eq!(
            sent[1],
            json!({ "type": "post_auth_message_response", "response": "hunter2" })
        );
        assert_eq!(
            sent[2],
            json!({ "type": "start_session", "cmd": ["/usr/bin/abyss-session"], "env": [] })
        );
        assert!(
            !con.said.iter().any(|s| s.contains("hunter2")),
            "a secret is never printed"
        );
    }

    #[test]
    fn a_wrong_password_cancels_and_asks_for_the_user_again() {
        let mut con = Fake {
            answers: answers(&["ada", "nope", "ada", "right"]),
            ..Fake::default()
        };
        let mut g = Greetd::new(&[
            secret("Password: "),
            json!({ "type": "error", "error_type": "auth_error", "description": "pam_authenticate" }),
            json!({ "type": "success" }),
            secret("Password: "),
            json!({ "type": "success" }),
            json!({ "type": "success" }),
        ]);
        assert!(login(&mut con, &mut g, &[abyss()]).unwrap());
        let kinds: Vec<String> = g
            .requests()
            .iter()
            .map(|r| r["type"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            kinds,
            [
                "create_session",
                "post_auth_message_response",
                "cancel_session",
                "create_session",
                "post_auth_message_response",
                "start_session"
            ]
        );
        assert!(con.said.iter().any(|s| s.contains("Try again")));
        assert!(
            !con.said.iter().any(|s| s.contains("pam_authenticate")),
            "PAM's text is not shown"
        );
    }

    #[test]
    fn info_messages_are_shown_and_answered_with_nothing() {
        let mut con = Fake {
            answers: answers(&["ada"]),
            ..Fake::default()
        };
        let mut g = Greetd::new(&[
            json!({ "type": "auth_message", "auth_message_type": "info", "auth_message": "Touch the key" }),
            json!({ "type": "success" }),
            json!({ "type": "success" }),
        ]);
        assert!(login(&mut con, &mut g, &[abyss()]).unwrap());
        assert_eq!(con.said, vec!["Touch the key".to_owned()]);
        assert_eq!(
            g.requests()[1],
            json!({ "type": "post_auth_message_response", "response": null })
        );
    }

    #[test]
    fn end_of_input_gives_up_and_cancels_a_started_session() {
        let mut con = Fake::default();
        let mut g = Greetd::new(&[]);
        assert!(!login(&mut con, &mut g, &[abyss()]).unwrap());
        assert!(g.requests().is_empty(), "nothing was started");

        let mut con = Fake {
            answers: VecDeque::from([Some("ada".to_owned()), None]),
            ..Fake::default()
        };
        let mut g = Greetd::new(&[secret("Password: "), json!({ "type": "success" })]);
        assert!(!login(&mut con, &mut g, &[abyss()]).unwrap());
        assert_eq!(g.requests()[1], json!({ "type": "cancel_session" }));
    }

    #[test]
    fn a_blank_user_asks_again_without_touching_greetd() {
        let mut con = Fake {
            answers: answers(&["  ", "ada", "pw"]),
            ..Fake::default()
        };
        let mut g = Greetd::new(&[
            secret("Password: "),
            json!({ "type": "success" }),
            json!({ "type": "success" }),
        ]);
        assert!(login(&mut con, &mut g, &[abyss()]).unwrap());
        assert_eq!(g.requests()[0]["username"], "ada");
    }

    #[test]
    fn several_sessions_are_numbered_and_enter_is_the_first() {
        let prev = Session {
            name: "Abyss (previous build)".into(),
            cmd: vec!["/usr/bin/abyss-session-previous".into()],
        };
        let both = [abyss(), prev.clone()];
        for (typed, want) in [("2", &prev), ("", &both[0]), ("9", &both[0]), ("x", &both[0])] {
            let mut con = Fake {
                answers: answers(&["ada", "pw", typed]),
                ..Fake::default()
            };
            let mut g = Greetd::new(&[
                secret("Password: "),
                json!({ "type": "success" }),
                json!({ "type": "success" }),
            ]);
            assert!(login(&mut con, &mut g, &both).unwrap());
            assert_eq!(g.requests()[2]["cmd"], json!(want.cmd), "typed {typed:?}");
        }
    }

    #[test]
    fn an_oversized_or_unknown_reply_is_an_error_not_a_hang() {
        let mut huge = Vec::new();
        huge.extend(((MAX_REPLY + 1) as u32).to_ne_bytes());
        assert!(recv(&mut huge.as_slice()).is_err());
        let g = Greetd::new(&[json!({ "type": "surprise" })]);
        assert!(recv(&mut g.replies.as_slice()).is_err());
    }
}
