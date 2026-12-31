// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-ctl wait`: block until the session reaches a state, so a script need
//! not sleep a fixed time between steps.
//!
//! - `wait window [--app-id ID] [--title TEXT] [--timeout MS]`: a matching
//!   window exists; prints it.
//! - `wait gone [same filters]`: no matching window remains.
//! - `wait stable [--for MS] [--timeout MS]`: the screen stopped changing,
//!   judged by two scripted screenshots `--for` apart (default 300) being
//!   byte-identical; prints the last one's path. Needs `misc { scripted-input }`.
//!
//! Exit 0 on success, 1 on timeout. The default timeout is 10 s.

use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const POLL: Duration = Duration::from_millis(100);

struct Opts {
    app_id: Option<String>,
    title: Option<String>,
    timeout: Duration,
    stable_for: Duration,
}

fn opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        app_id: None,
        title: None,
        timeout: Duration::from_secs(10),
        stable_for: Duration::from_millis(300),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |what: &str| it.next().cloned().ok_or_else(|| format!("{what} needs a value"));
        let ms = |v: String, what: &str| {
            v.parse::<u64>()
                .map(Duration::from_millis)
                .map_err(|_| format!("{what} needs milliseconds"))
        };
        match arg.as_str() {
            "--app-id" => o.app_id = Some(value("--app-id")?),
            "--title" => o.title = Some(value("--title")?),
            "--timeout" => o.timeout = ms(value("--timeout")?, "--timeout")?,
            "--for" => o.stable_for = ms(value("--for")?, "--for")?,
            other => return Err(format!("unexpected wait argument {other:?}")),
        }
    }
    Ok(o)
}

/// Whether window `w` (a `get_windows` row) matches the filters: `app_id`
/// exactly, `title` as a substring. No filters match every window.
fn matches(w: &Value, app_id: Option<&str>, title: Option<&str>) -> bool {
    app_id.is_none_or(|a| w["app_id"].as_str() == Some(a))
        && title.is_none_or(|t| w["title"].as_str().is_some_and(|s| s.contains(t)))
}

fn rpc(socket: &str, method: &str, params: Value) -> Result<Value, String> {
    let stream = UnixStream::connect(socket).map_err(|e| format!("{socket}: {e}"))?;
    super::call(stream, method, params)
}

fn found(socket: &str, o: &Opts) -> Result<Option<Value>, String> {
    let list = rpc(socket, "get_windows", Value::Null)?;
    Ok(list
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|w| matches(w, o.app_id.as_deref(), o.title.as_deref()))
        })
        .cloned())
}

pub fn run(args: &[String], socket: &str) -> Result<String, String> {
    let (what, rest) = args.split_first().ok_or("wait needs window, gone or stable")?;
    let o = opts(rest)?;
    let deadline = Instant::now() + o.timeout;
    let timeout = |what: &str| format!("timed out after {} ms waiting for {what}", o.timeout.as_millis());
    match what.as_str() {
        "window" | "gone" => {
            let want = what == "window";
            loop {
                let hit = found(socket, &o)?;
                if hit.is_some() == want {
                    return Ok(hit.map_or_else(|| "gone".into(), |w| w.to_string()));
                }
                if Instant::now() >= deadline {
                    return Err(timeout(if want { "a window" } else { "the window to go" }));
                }
                std::thread::sleep(POLL);
            }
        }
        "stable" => {
            let shot = |n: u32| -> Result<std::path::PathBuf, String> {
                let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
                let path =
                    std::path::PathBuf::from(dir).join(format!("ec-wait-{}-{n}.png", std::process::id()));
                let _ = std::fs::remove_file(&path);
                rpc(socket, "capture_screenshot", json!({"out": path}))?;
                while !path.exists() {
                    if Instant::now() >= deadline {
                        return Err(timeout("a screenshot"));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(path)
            };
            let mut prev = shot(0)?;
            for n in 1.. {
                std::thread::sleep(o.stable_for);
                if Instant::now() >= deadline {
                    let _ = std::fs::remove_file(&prev);
                    return Err(timeout("the screen to settle"));
                }
                let next = shot(n)?;
                let same = std::fs::read(&prev).ok() == std::fs::read(&next).ok();
                let _ = std::fs::remove_file(&prev);
                if same {
                    return Ok(next.display().to_string());
                }
                prev = next;
            }
            unreachable!()
        }
        other => Err(format!(
            "unknown wait target {other:?}; expected window, gone or stable"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn filters_match_app_id_exactly_and_title_as_a_substring() {
        let w = json!({"app_id": "org.mozilla.firefox", "title": "CompTIA practice - Firefox"});
        assert!(matches(&w, Some("org.mozilla.firefox"), None));
        assert!(!matches(&w, Some("firefox"), None));
        assert!(matches(&w, None, Some("practice")));
        assert!(!matches(&w, None, Some("Nope")));
        assert!(matches(&w, None, None));
        assert!(!matches(&json!({"app_id": null, "title": null}), None, Some("x")));
    }

    #[test]
    fn options_parse_and_reject_junk() {
        let o = opts(&s(&["--app-id", "a", "--timeout", "250", "--for", "50"])).unwrap();
        assert_eq!(o.app_id.as_deref(), Some("a"));
        assert_eq!(o.timeout, Duration::from_millis(250));
        assert_eq!(o.stable_for, Duration::from_millis(50));
        assert!(opts(&s(&["--timeout", "soon"])).is_err());
        assert!(opts(&s(&["--timeout"])).is_err());
        assert!(opts(&s(&["--bogus"])).is_err());
        assert!(run(&s(&["sideways"]), "/nonexistent").is_err());
    }
}
