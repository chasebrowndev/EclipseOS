// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-settingsctl`: every action of the Settings app that is not already an
//! `ec-ctl` verb, for people and AI agents.
//!
//! It holds no authority. Each command runs the Settings app's own code (this
//! crate's library and `ec_services`), so privileged writes still go through
//! `pkexec` and their polkit prompt, and compositor writes through the control
//! socket's capability check. `ec-ctl <group> …` forwards here verbatim.
//!
//! Exit 0 success, 1 failure (a polkit denial included), 2 usage. `--json`
//! prints one JSON value, errors as `{"ok":false,"error":…}`. `--dry-run` on a
//! mutation validates and reports, and writes nothing.

use std::io::Write;
use std::process::ExitCode;

use serde_json::{json, Value};

mod cli;
mod radio;
mod system;
mod terminal;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let (code, out, err) = cli::run(&argv);
    // A closed pipe (`| head`) is not a failure of the command.
    let _ = std::io::stdout().write_all(out.as_bytes());
    let _ = std::io::stderr().write_all(err.as_bytes());
    ExitCode::from(code)
}

/// Why a command did not do what was asked.
#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// The command line is wrong: exit 2.
    Usage(String),
    /// It could not be done: exit 1.
    Error(String),
}

impl From<String> for Fail {
    fn from(why: String) -> Self {
        Fail::Error(why)
    }
}

/// What a command answers: the JSON, and the sentence shown without `--json`.
/// No sentence means the JSON is the answer (every read).
#[derive(Debug)]
pub struct Out {
    pub json: Value,
    pub text: Option<String>,
}

pub type Res = Result<Out, Fail>;

/// A read's answer.
pub fn data(json: Value) -> Res {
    Ok(Out { json, text: None })
}

/// A mutation that happened (`changed`) or had nothing to do.
pub fn done(changed: bool, text: impl Into<String>) -> Res {
    Ok(Out {
        json: json!({"ok": true, "changed": changed}),
        text: Some(text.into()),
    })
}

/// A mutation under `--dry-run`: what it would do.
pub fn dry(mut would: Value) -> Res {
    would["ok"] = json!(true);
    would["dry_run"] = json!(true);
    Ok(Out {
        json: would,
        text: None,
    })
}

pub fn usage(why: impl Into<String>) -> Fail {
    Fail::Usage(why.into())
}
