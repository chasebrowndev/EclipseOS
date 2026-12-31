// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-ctl` — thin CLI over the abyss control socket (COMP-13 §2.3).
//!
//! It holds no authority: it opens `$XDG_RUNTIME_DIR/eclipse/abyss.sock` and
//! writes JSON-RPC. The compositor decides what is allowed; anything this
//! tool can do, a shell one-liner can do too. Keep it that way.

use std::{
    io::{BufRead, BufReader, IsTerminal, Write},
    os::unix::net::UnixStream,
    process::ExitCode,
};

use serde_json::{json, Value};

mod migrate;
mod prepare;
mod progress;
mod table;
mod wait;

/// The command line with ec-ctl's own flags taken out of it.
#[derive(Default)]
struct Line {
    words: Vec<String>,
    flags: Flags,
    json: bool,
    help: bool,
    socket: Option<String>,
    /// The command-specific global flags given, to check against the table.
    given: Vec<&'static str>,
}

/// Whether the words so far open a free-text tail, where every further word,
/// whatever it looks like, is the user's: the text of `type`, and a widget's
/// command from ARGV0 on.
fn in_free_text(words: &[String]) -> bool {
    let w = |i: usize| words.get(i).map(String::as_str).unwrap_or_default();
    (w(0) == "type" && words.len() >= 2)
        || (w(0) == "config"
            && w(1) == "widget"
            && w(2) == "set"
            && matches!(w(4), "exec" | "stream")
            && words.len() >= 6)
}

/// Pull ec-ctl's flags out of `args`. Nothing after `--`, or inside a
/// free-text tail, is a flag.
fn split(args: impl IntoIterator<Item = String>) -> Result<Line, String> {
    let mut line = Line::default();
    let mut args = args.into_iter();
    let mut literal = false;
    while let Some(arg) = args.next() {
        if literal {
            line.words.push(arg);
            continue;
        }
        if in_free_text(&line.words) {
            if arg == "--dry-run" && line.words[0] == "config" {
                return Err(
                    "put --dry-run before ARGV0, or write `--` before ARGV0 to pass it to \
                            the widget's command"
                        .into(),
                );
            }
            line.words.push(arg);
            continue;
        }
        let mut value = |what: &str| args.next().ok_or_else(|| format!("{what} needs a value"));
        match arg.as_str() {
            "--" => literal = true,
            "--json" => line.json = true,
            "--help" | "-h" => line.help = true,
            "--socket" => line.socket = Some(value("--socket")?),
            "--all" => {
                line.flags.all = true;
                line.given.push("--all");
            }
            "--changed" => {
                line.flags.changed = true;
                line.given.push("--changed");
            }
            "--dry-run" => {
                line.flags.dry_run = true;
                line.given.push("--dry-run");
            }
            "--physical" => {
                line.flags.physical = true;
                line.given.push("--physical");
            }
            "--file" => {
                line.flags.file = Some(value("--file")?);
                line.given.push("--file");
            }
            "--only" => {
                line.flags.only = Some(value("--only")?);
                line.given.push("--only");
            }
            // `screenshot` has its own `--output`; elsewhere it names the
            // frame that `--physical` coordinates are pixels of.
            "--output" if line.words.first().is_none_or(|w| w != "screenshot") => {
                line.flags.output = Some(value("--output")?);
                line.given.push("--output");
            }
            _ => line.words.push(arg),
        }
    }
    Ok(line)
}

/// Report a failure: `{"ok":false,"error":…}` under `--json`, else stderr.
fn fail(json: bool, error: &str, code: u8) -> ExitCode {
    if json {
        println!("{}", json!({"ok": false, "error": error}));
    } else {
        eprintln!("ec-ctl: {error}");
    }
    ExitCode::from(code)
}

/// The program and arguments for a command line in a forwarded group. It
/// reads the raw words, before [`split`] takes any flag, so they arrive as
/// typed. Help and a bare group word stay here.
fn forwarded(args: &[String]) -> Result<Option<(&'static str, Vec<String>)>, String> {
    let mut lead = 0;
    let (mut json, mut dry_run, mut socket) = (false, false, false);
    while let Some(arg) = args.get(lead) {
        match arg.as_str() {
            "--json" => json = true,
            "--dry-run" => dry_run = true,
            "--socket" => {
                socket = true;
                lead += 1;
            }
            _ => break,
        }
        lead += 1;
    }
    let Some(program) = args.get(lead).and_then(|w| table::forwarder(w)) else {
        return Ok(None);
    };
    let flags = || args.iter().take_while(|a| *a != "--");
    if args.len() == lead + 1 || flags().any(|a| a == "--help" || a == "-h") {
        return Ok(None);
    }
    if socket || flags().any(|a| a == "--socket") {
        return Err(format!(
            "--socket is not an option of `ec-ctl {}`; set ECLIPSE_SOCKET_DIR",
            args[lead]
        ));
    }
    if program != table::SECRET {
        return Ok(Some((program, args.to_vec())));
    }
    // ec-secret has no dry run: forwarding one would write for real.
    if dry_run || flags().any(|a| a == "--dry-run") {
        return Err("`ec-ctl account` has no --dry-run".into());
    }
    let mut rest = args[lead..].to_vec();
    if json {
        rest.push("--json".into());
    }
    Ok(Some((program, rest)))
}

fn print_help(cmds: &[&table::Cmd], json: bool) -> ExitCode {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&table::as_json(cmds)).unwrap_or_default()
        );
    } else if cmds.len() == table::COMMANDS.len() {
        print!("{}", table::index());
    } else {
        print!("{}", table::render(cmds));
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    // Restore the default SIGPIPE so `ec-ctl windows | head` exits quietly
    // instead of panicking on a closed stdout.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let wants_json = raw_args.iter().any(|a| a == "--json");
    match forwarded(&raw_args) {
        Err(e) => return fail(wants_json, &e, 2),
        Ok(Some((program, args))) => {
            use std::os::unix::process::CommandExt;
            let e = std::process::Command::new(program).args(args).exec();
            return fail(wants_json, &format!("cannot run {program}: {e}"), 1);
        }
        Ok(None) => {}
    }
    let line = match split(raw_args) {
        Ok(l) => l,
        Err(e) => return fail(wants_json, &e, 2),
    };
    let Line {
        words: args,
        flags,
        json: raw,
        help,
        socket,
        given,
    } = line;
    let all = || table::COMMANDS.iter().collect::<Vec<_>>();
    if args.is_empty() {
        return print_help(&all(), raw);
    }
    if args[0] == "help" {
        let cmds = match args.len() {
            1 => all(),
            _ => table::matching(&args[1..]),
        };
        if cmds.is_empty() {
            let e = format!("no command {:?}; see `ec-ctl help`", args[1..].join(" "));
            return fail(raw, &e, 2);
        }
        return print_help(&cmds, raw);
    }
    if help {
        return print_help(&table::for_line(&args), raw);
    }
    // Only what the table lists is dispatched, so help cannot omit a verb.
    let Some(cmd) = table::find(&args) else {
        let group = !table::matching(&args[..1]).is_empty();
        let e = if group {
            format!(
                "unknown command {:?}; see `ec-ctl help {}`",
                args.join(" "),
                args[0]
            )
        } else {
            format!("unknown command {:?}; see `ec-ctl help`", args[0])
        };
        return fail(raw, &e, 2);
    };
    // A flag the command does not take is refused, never ignored: a silently
    // dropped `--dry-run` would write for real.
    if let Some(flag) = given.iter().find(|g| !cmd.flags.iter().any(|f| f.name == **g)) {
        let e = format!(
            "{flag} is not an option of `ec-ctl {}`; see `ec-ctl help {}`",
            cmd.usage, args[0]
        );
        return fail(raw, &e, 2);
    }

    // `progress` talks to the per-user progress feed, not the compositor.
    if args[0] == "progress" {
        return progress::run(&args[1..], raw);
    }

    // `wait` polls the compositor until a condition holds.
    if args[0] == "wait" {
        let path = socket.unwrap_or_else(default_socket);
        return match wait::run(&args[1..], &path) {
            Ok(out) => {
                println!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => fail(raw, &e, 1),
        };
    }

    // `config migrate` never touches the socket: it edits the files in place,
    // and one of them is `policy.kdl`, which the socket may never write
    // (COMP-13 §1.3). It must also work with the compositor stopped.
    if args[0] == "config" && args.get(1).map(String::as_str) == Some("migrate") {
        let only_widget_order = match flags.only.as_deref() {
            None => false,
            Some("widget-order") => true,
            Some(other) => return fail(raw, &format!("--only takes widget-order, not {other}"), 2),
        };
        return match migrate::run(flags.dry_run, only_widget_order) {
            Ok(report) => {
                if raw {
                    println!("{}", json!({"ok": true, "report": report}));
                } else {
                    print!("{report}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(raw, &e, 1),
        };
    }

    let (method, params, table) = match parse(&args, &flags) {
        Ok(v) => v,
        Err(e) => {
            let e = format!("{e}\nsee `ec-ctl help {}`", args[0]);
            return fail(raw, &e, 2);
        }
    };

    let path = socket.unwrap_or_else(default_socket);
    let connect = || {
        UnixStream::connect(&path)
            .map_err(|e| format!("{path}: {e}\nis abyss running, and is this the same session?"))
    };

    if method == "subscribe" {
        return match connect() {
            Ok(stream) => watch(stream, params),
            Err(e) => fail(raw, &e, 1),
        };
    }
    // `call` sends its params exactly as given.
    let ready = if args[0] == "call" {
        prepare::Ready::Send(method, params)
    } else {
        let mut rpc = |m: &str, p: Value| call(connect()?, m, p);
        match prepare::prepare(method, params, &mut rpc) {
            Ok(r) => r,
            Err(prepare::Failure::Usage(e)) => return fail(raw, &e, 2),
            Err(prepare::Failure::Refused(e)) => return fail(raw, &e, 1),
        }
    };
    let (method, params) = match ready {
        prepare::Ready::Send(m, p) => (m, p),
        prepare::Ready::Done(result) => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
            return ExitCode::SUCCESS;
        }
    };

    let stream = match connect() {
        Ok(s) => s,
        Err(e) => return fail(raw, &e, 1),
    };
    let hold_for = (method == "press_key" && params["action"] == "down")
        .then(|| params["timeout_ms"].as_u64().unwrap_or(10_000));
    // `call` closes its stream when it returns; this copy keeps the
    // connection (and so the held key) open.
    let holder = hold_for.and_then(|_| stream.try_clone().ok());
    match call(stream, &method, params) {
        Ok(result) => {
            if method == "capture_screenshot" {
                return match wait_for_shot(&result) {
                    Ok(path) => {
                        if raw {
                            println!("{}", json!({"path": path}));
                        } else {
                            println!("{path}");
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(raw, &e, 1),
                };
            }
            if let (Some(ms), Some(_keep)) = (hold_for, holder) {
                // The compositor lets the key go when this connection closes
                // or the timeout passes, whichever is first: stay connected for
                // the timeout, so killing this process releases it early.
                println!("{result}");
                std::thread::sleep(std::time::Duration::from_millis(ms));
                return ExitCode::SUCCESS;
            }
            match table.filter(|_| !raw) {
                Some(t) => print_table(t, &result),
                None => println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default()),
            }
            exit_for(&result)
        }
        Err(e) => fail(raw, &e, 1),
    }
}

/// A dry run or a validation that found errors answers normally and fails.
fn exit_for(result: &Value) -> ExitCode {
    if result.get("valid") == Some(&Value::Bool(false)) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `--physical [--output NAME]` on a pointer command.
fn pixel_units(p: &mut Value, flags: &Flags) {
    if flags.physical {
        p["physical"] = json!(true);
        if let Some(o) = &flags.output {
            p["output"] = json!(o);
        }
    }
}

/// The compositor renders on its next frame, so the reply names the file
/// before it exists. It appears whole (written aside, then renamed).
fn wait_for_shot(result: &Value) -> Result<String, String> {
    let path = result["path"].as_str().ok_or("no path in the reply")?;
    for _ in 0..200 {
        if std::path::Path::new(path).exists() {
            return Ok(path.to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(format!("no screenshot appeared at {path} within 10s"))
}

/// `screenshot [--window H | --output NAME | --region X Y W H] [--out PATH] [--clipboard]`
fn screenshot(args: &[String]) -> Result<(String, Value, Option<Table>), String> {
    let mut p = json!({});
    let mut out = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut take = |what: &str| -> Result<String, String> {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{what} needs a value"))
        };
        match arg.as_str() {
            "--window" => {
                p["window"] = json!(take("--window")?
                    .parse::<u64>()
                    .map_err(|_| "--window needs a window handle".to_string())?)
            }
            "--output" => p["output"] = json!(take("--output")?),
            "--out" => out = Some(take("--out")?),
            "--clipboard" => p["clipboard"] = json!(true),
            "--no-clipboard" => {}
            "--region" => {
                for k in ["x", "y", "width", "height"] {
                    p[k] = json!(take("--region")?
                        .parse::<f64>()
                        .map_err(|_| "--region needs X Y W H as numbers".to_string())?);
                }
            }
            other => return Err(format!("unexpected screenshot argument {other:?}")),
        }
    }
    let out = match out {
        Some(o) => std::path::absolute(&o).map_err(|e| format!("--out: {e}"))?,
        None => {
            let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            std::path::PathBuf::from(dir).join(format!("ec-shot-{}-{nanos}.png", std::process::id()))
        }
    };
    p["out"] = json!(out);
    Ok(("capture_screenshot".into(), p, None))
}

fn default_socket() -> String {
    if let Some(dir) = std::env::var_os("ECLIPSE_SOCKET_DIR").filter(|d| !d.is_empty()) {
        return format!("{}/abyss.sock", dir.to_string_lossy());
    }
    let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/run/user/1000".into());
    format!("{base}/eclipse/abyss.sock")
}

/// Command-line flags that survive into `parse`. Grouped rather than passed
/// one by one so adding a verb's flag does not re-thread every call site.
#[derive(Default)]
struct Flags {
    all: bool,
    changed: bool,
    dry_run: bool,
    file: Option<String>,
    only: Option<String>,
    /// click/scroll/drag: coordinates are output frame pixels (what a
    /// screenshot shows), not logical pixels.
    physical: bool,
    /// With `--physical`: which output's frame; the focused one by default.
    output: Option<String>,
}

/// Which columns a listing prints. Anything not here falls back to JSON.
#[derive(Clone, Copy, Debug)]
enum Table {
    Outputs,
    Workspaces,
    Windows,
    /// `config list`. `changed` drops rows still at their default, which is
    /// what "show me what I have actually configured" means.
    Config {
        changed: bool,
    },
    ConfigKey,
    ConfigValue,
    ConfigCheck,
    Widgets,
    Wallpapers,
    Addons,
    /// `graphics`: the `graphics` object of `get_metrics`.
    Graphics,
}

type Parsed = (String, Value, Option<Table>);

fn parse(args: &[String], flags: &Flags) -> Result<Parsed, String> {
    // `ec-ctl set|get|unset …` is `ec-ctl config set|get|unset …`, as `apoth set` is.
    let aliased: Vec<String>;
    let args = if matches!(args.first().map(String::as_str), Some("set" | "get" | "unset")) {
        aliased = std::iter::once("config".to_owned())
            .chain(args.iter().cloned())
            .collect();
        &aliased[..]
    } else {
        args
    };
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let num = |i: usize| -> Result<u64, String> {
        a(i).parse::<u64>()
            .map_err(|_| format!("expected a number, got {:?}", a(i)))
    };
    Ok(match a(0) {
        "outputs" => (
            "get_outputs".into(),
            json!({"all": flags.all}),
            Some(Table::Outputs),
        ),
        "workspaces" => ("get_workspaces".into(), Value::Null, Some(Table::Workspaces)),
        "windows" => ("get_windows".into(), Value::Null, Some(Table::Windows)),
        "focused" => ("get_focused".into(), Value::Null, None),
        "metrics" => ("get_metrics".into(), Value::Null, None),
        "graphics" => ("get_metrics".into(), Value::Null, Some(Table::Graphics)),
        "dump" => ("dump_state".into(), Value::Null, None),
        "agents" => ("get_agents".into(), Value::Null, None),
        "theme" => ("get_theme".into(), json!({}), None),
        "secrets" => match a(1) {
            "unlock" => ("secrets_unlock_prompt".into(), json!({}), None),
            other => return Err(format!("unknown secrets subcommand {other:?}; expected unlock")),
        },
        "reload" => ("reload_config".into(), Value::Null, None),
        "open-power" => ("open_power".into(), Value::Null, None),
        "lock" => match a(1) {
            "" => ("lock_session".into(), json!({}), None),
            "--status" | "status" => ("get_lock_state".into(), json!({}), None),
            other => return Err(format!("lock takes --status or nothing, not {other:?}")),
        },
        "nightlight" => {
            let on = match a(1) {
                "on" => true,
                "off" => false,
                other => return Err(format!("nightlight takes on or off, not {other:?}")),
            };
            (
                "set_config_value".into(),
                json!({"path": "night-light.enabled", "value": on, "dry_run": flags.dry_run}),
                None,
            )
        }
        "addons" => ("get_config".into(), json!({}), Some(Table::Addons)),
        "watch" => {
            let events: Vec<Value> = args[1..].iter().map(|s| Value::String(s.clone())).collect();
            let params = if events.is_empty() {
                Value::Null
            } else {
                json!({"events": events})
            };
            ("subscribe".into(), params, None)
        }
        "output" => {
            // A number is the id; anything else is a connector name, which
            // `prepare` turns into the id.
            let id = match a(1) {
                "" => return Err("output needs an id or connector name".into()),
                v => v.parse::<u64>().map_or_else(|_| json!(v), |n| json!(n)),
            };
            match a(2) {
                "set" => (
                    "set_output".into(),
                    output_set(id, &args[3.min(args.len())..])?,
                    None,
                ),
                "overscan" => (
                    "set_output".into(),
                    json!({"output": id, "overscan": overscan_spec(a(3))?}),
                    None,
                ),
                "calibrate" => {
                    let action = match a(3) {
                        "" | "start" => "start",
                        "commit" => "commit",
                        "cancel" => "cancel",
                        other => return Err(format!("expected start|commit|cancel, got {other:?}")),
                    };
                    (
                        "calibrate_output".into(),
                        json!({"output": id, "action": action}),
                        None,
                    )
                }
                other => return Err(format!("unknown output subcommand {other:?}")),
            }
        }
        "config" => {
            let path = a(2);
            let need_path = |verb: &str| -> Result<String, String> {
                if path.is_empty() {
                    Err(format!("config {verb} needs a setting path"))
                } else {
                    Ok(path.to_string())
                }
            };
            let file = || match flags.file.as_deref() {
                None => Value::Null,
                Some(f) => json!(f),
            };
            match a(1) {
                "" | "list" => {
                    let mut params = json!({"schema": false});
                    if let Value::String(f) = file() {
                        params["file"] = json!(f);
                    }
                    (
                        "get_config".into(),
                        params,
                        Some(Table::Config {
                            changed: flags.changed,
                        }),
                    )
                }
                "describe" => (
                    "get_config".into(),
                    json!({"schema": true, "path": need_path("describe")?}),
                    Some(Table::ConfigKey),
                ),
                "get" => (
                    "get_config".into(),
                    json!({"schema": false, "path": need_path("get")?}),
                    Some(Table::ConfigValue),
                ),
                "set" => config_set(&args[2..], flags)?,
                "unset" => config_unset(&args[2..], flags)?,
                verb @ ("add" | "remove") => {
                    let path = need_path(verb)?;
                    if args.len() < 4 {
                        return Err(format!("config {verb} needs at least one item"));
                    }
                    (
                        prepare::LIST_EDIT.into(),
                        json!({"path": path, "items": args[3..], "add": verb == "add",
                               "dry_run": flags.dry_run}),
                        None,
                    )
                }
                "validate" => {
                    // `config validate [FILE]` — the positional is the same
                    // abyss|policy name `--file` takes.
                    let named = if path.is_empty() { file() } else { json!(path) };
                    let mut params = json!({});
                    if let Value::String(f) = named {
                        params["file"] = json!(f);
                    }
                    ("validate_config".into(), params, Some(Table::ConfigCheck))
                }
                "widget" => widget(&args[2..], flags)?,
                "wallpaper" => wallpaper(&args[2..], flags)?,
                other => return Err(format!("unknown config subcommand {other:?}")),
            }
        }
        "setup" => match a(1) {
            // The one key, through the one write path: ec-setup (D-07 §4)
            // re-runs when `setup.complete` is false, and nothing else about
            // the config changes, `setup.profile` included.
            "reset" => (
                "set_config_value".into(),
                json!({"path": "setup.complete", "value": false, "dry_run": flags.dry_run}),
                None,
            ),
            other => return Err(format!("unknown setup subcommand {other:?}; expected reset")),
        },
        "focus" => ("focus_window".into(), json!({"handle": num(1)?}), None),
        "close" => ("close_window".into(), json!({"handle": num(1)?}), None),
        "float" => {
            let on = match a(2) {
                "on" | "true" | "yes" => true,
                "off" | "false" | "no" => false,
                other => return Err(format!("expected on|off, got {other:?}")),
            };
            (
                "set_floating".into(),
                json!({"handle": num(1)?, "floating": on}),
                None,
            )
        }
        "click" => {
            let f = |i: usize| -> Result<f64, String> {
                a(i).parse::<f64>()
                    .map_err(|_| format!("expected a number, got {:?}", a(i)))
            };
            let mut p = json!({"x": f(1)?, "y": f(2)?});
            if !a(3).is_empty() {
                p["button"] = json!(a(3));
            }
            if !a(4).is_empty() {
                p["count"] = json!(num(4)?);
            }
            pixel_units(&mut p, flags);
            ("click_at".into(), p, None)
        }
        "scroll" => {
            let f = |i: usize| -> Result<f64, String> {
                a(i).parse::<f64>()
                    .map_err(|_| format!("expected a number, got {:?}", a(i)))
            };
            let mut p = json!({"x": f(1)?, "y": f(2)?, "dx": f(3)?, "dy": f(4)?});
            pixel_units(&mut p, flags);
            ("scroll_at".into(), p, None)
        }
        "drag" => {
            let f = |i: usize| -> Result<f64, String> {
                a(i).parse::<f64>()
                    .map_err(|_| format!("expected a number, got {:?}", a(i)))
            };
            let mut p = json!({"x": f(1)?, "y": f(2)?, "to_x": f(3)?, "to_y": f(4)?});
            let mut mods = Vec::new();
            let mut rest = args[5..].iter();
            while let Some(arg) = rest.next() {
                let mut value = |what: &str| -> Result<u64, String> {
                    rest.next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .ok_or_else(|| format!("{what} needs a number"))
                };
                match arg.as_str() {
                    "left" | "right" | "middle" => p["button"] = json!(arg),
                    "ctrl" | "alt" | "shift" | "logo" => mods.push(json!(arg)),
                    "--hold-ms" => p["hold_ms"] = json!(value("--hold-ms")?),
                    "--steps" => p["steps"] = json!(value("--steps")?),
                    other => return Err(format!("unexpected drag argument {other:?}")),
                }
            }
            if !mods.is_empty() {
                p["modifiers"] = Value::Array(mods);
            }
            pixel_units(&mut p, flags);
            ("drag_at".into(), p, None)
        }
        "desktops" => ("get_desktop_grid".into(), Value::Null, None),
        "desktop" => {
            let dir = a(1);
            if !["left", "right", "up", "down"].contains(&dir) {
                return Err(format!("expected left|right|up|down, got {dir:?}"));
            }
            ("switch_desktop_direction".into(), json!({"direction": dir}), None)
        }
        "menu" => {
            let f = |i: usize| -> Result<f64, String> {
                a(i).parse::<f64>()
                    .map_err(|_| format!("expected a number, got {:?}", a(i)))
            };
            (
                "open_window_menu".into(),
                json!({"id": num(1)?, "x": f(2)?, "y": f(3)?}),
                None,
            )
        }
        "preview" => {
            let f = |i: usize| -> Result<f64, String> {
                a(i).parse::<f64>()
                    .map_err(|_| format!("expected a number, got {:?}", a(i)))
            };
            (
                "show_window_preview".into(),
                json!({"id": num(1)?, "x": f(2)?, "y": f(3)?, "width": f(4)?, "height": f(5)?}),
                None,
            )
        }
        "preview-hide" => ("hide_window_preview".into(), Value::Null, None),
        "thumbs" => {
            let f = |s: &str| -> Result<f64, String> {
                s.parse::<f64>()
                    .map_err(|_| format!("expected a number, got {s:?}"))
            };
            let rect = |w: &[String]| -> Result<Value, String> {
                Ok(json!({"x": f(&w[0])?, "y": f(&w[1])?, "width": f(&w[2])?, "height": f(&w[3])?}))
            };
            let mut rest = &args[1..];
            let mut cards = Vec::new();
            let mut clip = None;
            while !rest.is_empty() {
                if rest[0] == "clip" {
                    if rest.len() != 5 {
                        return Err("clip needs X Y W H".into());
                    }
                    clip = Some(rect(&rest[1..5])?);
                    break;
                }
                if rest.len() < 5 {
                    return Err("each card needs HANDLE X Y W H".into());
                }
                let handle = rest[0]
                    .parse::<u64>()
                    .map_err(|_| format!("expected a window handle, got {:?}", rest[0]))?;
                let mut card = rect(&rest[1..5])?;
                card["handle"] = json!(handle);
                rest = &rest[5..];
                if rest.first().is_some_and(|w| w == "dim") {
                    let d = rest.get(1).ok_or("dim needs a number from 0 to 1")?;
                    card["dim"] = json!(f(d)?);
                    rest = &rest[2..];
                }
                cards.push(card);
            }
            if cards.is_empty() {
                return Err("thumbs needs at least one HANDLE X Y W H".into());
            }
            let mut p = json!({ "cards": cards });
            if let Some(clip) = clip {
                p["clip"] = clip;
            }
            ("show_window_thumbs".into(), p, None)
        }
        "thumbs-hide" => ("hide_window_thumbs".into(), Value::Null, None),
        "screenshot" => screenshot(&args[1..])?,
        "type" => ("type_text".into(), json!({"text": args[1..].join(" ")}), None),
        "key" => {
            let mut action = "press";
            let mut timeout = None;
            let mut rest = Vec::new();
            let mut it = args[1..].iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--down" => action = "down",
                    "--up" => action = "up",
                    "--timeout" => {
                        timeout = Some(
                            it.next()
                                .and_then(|v| v.parse::<u64>().ok())
                                .ok_or("--timeout needs milliseconds")?,
                        )
                    }
                    _ => rest.push(arg.clone()),
                }
            }
            let Some(key) = rest.first() else {
                return Err("key needs a keysym name".into());
            };
            let mut p = json!({"key": key, "modifiers": rest[1..].to_vec()});
            if action != "press" {
                p["action"] = json!(action);
            }
            if let Some(t) = timeout {
                p["timeout_ms"] = json!(t);
            }
            ("press_key".into(), p, None)
        }
        "workspace" => ("switch_workspace".into(), json!({"workspace": num(1)?}), None),
        "move" => (
            "move_to_workspace".into(),
            json!({"handle": num(1)?, "workspace": num(2)?}),
            None,
        ),
        "agent" if a(1) == "install" => {
            // The compositor wants an absolute, existing directory and
            // canonicalises it itself; only a relative path is resolved here.
            let dir = a(2);
            if dir.is_empty() {
                return Err("agent install needs a package directory".into());
            }
            let path = std::path::absolute(dir).map_err(|e| format!("{dir}: {e}"))?;
            let path = path.to_str().ok_or("path is not UTF-8")?.to_owned();
            ("agent_install".into(), json!({"path": path}), None)
        }
        "agent" => {
            // `ec-ctl agent pause|resume ID|--all`, `agent terminate|revoke ID`.
            // The compositor refuses `all` where it makes no sense.
            let verb = match a(1) {
                v @ ("pause" | "resume" | "terminate") => format!("{v}_agent"),
                "revoke" => "revoke_grants".to_string(),
                other => return Err(format!("expected pause|resume|terminate|revoke, got {other:?}")),
            };
            let params = if flags.all && a(2).is_empty() {
                json!({"all": true})
            } else {
                json!({"id": num(2)?})
            };
            (verb, params, None)
        }
        "call" => {
            let method = a(1);
            if method.is_empty() {
                return Err("expected a method name".into());
            }
            let params = match args.get(2) {
                None => Value::Null,
                Some(s) => serde_json::from_str(s).map_err(|e| format!("params: {e}"))?,
            };
            (method.to_string(), params, None)
        }
        other => return Err(format!("unknown command {other:?}")),
    })
}

/// `config widget …` → `get_config` or `set_config_collection` (ADR 0065).
fn widget(args: &[String], flags: &Flags) -> Result<Parsed, String> {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let name = |verb: &str| -> Result<String, String> {
        match a(1) {
            "" => Err(format!("config widget {verb} needs a widget name")),
            n => Ok(n.to_string()),
        }
    };
    let write = |op: &str, name: String, extra: Value| -> Parsed {
        let mut p = json!({"collection": "widget", "op": op, "name": name, "dry_run": flags.dry_run});
        if let (Value::Object(p), Value::Object(extra)) = (&mut p, extra) {
            p.extend(extra);
        }
        ("set_config_collection".into(), p, None)
    };
    Ok(match a(0) {
        "" | "list" => (
            "get_config".into(),
            json!({"file": "abyss"}),
            Some(Table::Widgets),
        ),
        "set" => {
            let name = name("set")?;
            let rest = &args[2.min(args.len())..];
            let entry = match rest.first().map(String::as_str) {
                None => return Err("config widget set needs exec|stream|source … or a JSON entry".into()),
                Some(kind @ ("exec" | "stream")) => {
                    if rest.len() < 2 {
                        return Err(format!("{kind} needs a command"));
                    }
                    json!({"kind": kind, "exec": rest[1..]})
                }
                Some("source") => match rest {
                    [_, source] => json!({"kind": "source", "source": source}),
                    [_, source, format] => json!({"kind": "source", "source": source, "format": format}),
                    _ => return Err("source takes SOURCE [FORMAT]".into()),
                },
                Some(raw) => serde_json::from_str(raw).map_err(|e| format!("entry: {e}"))?,
            };
            write("upsert", name, json!({"entry": entry}))
        }
        "rm" | "remove" => write("remove", name("rm")?, json!({})),
        "mv" | "move" => {
            let index: u64 = a(2)
                .parse()
                .map_err(|_| format!("config widget mv needs an index, got {:?}", a(2)))?;
            write("move", name("mv")?, json!({"index": index}))
        }
        "review" => ("review_widget".into(), json!({"name": name("review")?}), None),
        "rename" => {
            let new_name = a(2);
            if new_name.is_empty() {
                return Err("config widget rename needs OLD NEW".into());
            }
            write("rename", name("rename")?, json!({"new_name": new_name}))
        }
        other => return Err(format!("unknown config widget subcommand {other:?}")),
    })
}

/// `config wallpaper …` over the `wallpaper.output` collection.
fn wallpaper(args: &[String], flags: &Flags) -> Result<Parsed, String> {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let name = |verb: &str| -> Result<&str, String> {
        match a(1) {
            "" => Err(format!("config wallpaper {verb} needs an output name")),
            n => Ok(n),
        }
    };
    Ok(match a(0) {
        "" | "list" => (
            "get_config".into(),
            json!({"file": "abyss"}),
            Some(Table::Wallpapers),
        ),
        "set" => {
            let name = name("set")?;
            let words = &args[2.min(args.len())..];
            if words.is_empty() {
                return Err("config wallpaper set needs path=, mode= or color=".into());
            }
            let mut changes = serde_json::Map::new();
            for word in words {
                let (key, value) = word
                    .split_once('=')
                    .ok_or_else(|| format!("`{word}` is not key=value"))?;
                if !matches!(key, "path" | "mode" | "color") {
                    return Err(format!(
                        "unknown wallpaper key {key:?}; expected path, mode or color"
                    ));
                }
                let value = match value {
                    "" => Value::Null,
                    // The compositor's working directory is not the caller's.
                    v if key == "path" && !v.starts_with('~') => {
                        json!(std::path::absolute(v).map_err(|e| format!("path: {e}"))?)
                    }
                    v => json!(v),
                };
                if changes.insert(key.to_owned(), value).is_some() {
                    return Err(format!("`{key}` is given twice"));
                }
            }
            (
                prepare::WALLPAPER_SET.into(),
                json!({"name": name, "changes": changes, "dry_run": flags.dry_run}),
                None,
            )
        }
        "rm" | "remove" => (
            "set_config_collection".into(),
            json!({"collection": "wallpaper.output", "op": "remove", "name": name("rm")?,
                   "dry_run": flags.dry_run}),
            None,
        ),
        other => return Err(format!("unknown config wallpaper subcommand {other:?}")),
    })
}

/// `output ID set KEY=VALUE...` → one `set_output`.
fn output_set(id: Value, words: &[String]) -> Result<Value, String> {
    if words.is_empty() {
        return Err("output set needs KEY=VALUE (scale, mode, transform, position, enabled, vrr)".into());
    }
    let mut p = json!({ "output": id });
    for word in words {
        let (key, v) = word
            .split_once('=')
            .ok_or_else(|| format!("`{word}` is not key=value"))?;
        if p.get(key).is_some() {
            return Err(format!("`{key}` is given twice"));
        }
        p[key] = match key {
            "scale" => json!(v
                .parse::<f64>()
                .map_err(|_| format!("scale needs a number, got {v:?}"))?),
            "mode" | "transform" => json!(v),
            "position" => {
                let xy = v
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.trim().parse::<i32>().ok()?, y.trim().parse::<i32>().ok()?)));
                let (x, y) = xy.ok_or_else(|| format!("position needs X,Y, got {v:?}"))?;
                json!({"x": x, "y": y})
            }
            "enabled" | "vrr" => match v {
                "on" => json!(true),
                "off" => json!(false),
                _ => return Err(format!("{key} takes on or off, got {v:?}")),
            },
            other => return Err(format!("unknown output key {other:?}")),
        };
    }
    Ok(p)
}

/// `48` (uniform) or `top=20,bottom=20,left=40` (per edge, any subset).
/// Kept here rather than in the compositor so the wire stays plain JSON.
fn overscan_spec(raw: &str) -> Result<Value, String> {
    if raw.is_empty() {
        return Err("expected a pixel count, or top=N,bottom=N,left=N,right=N".into());
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Ok(json!(n));
    }
    let mut obj = serde_json::Map::new();
    for part in raw.split(',') {
        let (edge, px) = part
            .split_once('=')
            .ok_or_else(|| format!("expected edge=px, got {part:?}"))?;
        if !matches!(edge, "top" | "bottom" | "left" | "right") {
            return Err(format!("unknown edge {edge:?}"));
        }
        let px: i64 = px
            .parse()
            .map_err(|_| format!("{edge}: expected a number, got {px:?}"))?;
        obj.insert(edge.into(), json!(px));
    }
    Ok(Value::Object(obj))
}

/// `config set` arguments (after `set`), as the apoth grammar: every word is `key=value`
/// (split at the first `=`), or the legacy single pair `key value...` (rest joined by
/// spaces). One pair is `set_config_value`; several are one atomic `set_config_values`, so a
/// rejected pair writes nothing. Values leave here as words; `prepare` types them from the
/// schema.
fn config_set(words: &[String], flags: &Flags) -> Result<Parsed, String> {
    const USE: &str = "usage: ec-ctl set KEY=VALUE [KEY=VALUE...] | KEY VALUE";
    let pairs = parse_pairs(words).map_err(|m| format!("{m}\n{USE}"))?;
    let edits = pairs.into_iter().map(|(k, v)| (k, json!(v))).collect();
    Ok(write_keys(edits, flags))
}

/// `config unset KEY...`: a `null` value takes the key out of the file.
fn config_unset(words: &[String], flags: &Flags) -> Result<Parsed, String> {
    if words.is_empty() {
        return Err("config unset needs a setting path".into());
    }
    let edits = words.iter().map(|k| (k.clone(), Value::Null)).collect();
    Ok(write_keys(edits, flags))
}

fn write_keys(mut edits: Vec<(String, Value)>, flags: &Flags) -> Parsed {
    if edits.len() == 1 {
        let (k, v) = edits.remove(0);
        let p = json!({"path": k, "value": v, "dry_run": flags.dry_run});
        return ("set_config_value".into(), p, None);
    }
    let edits: Vec<Value> = edits
        .into_iter()
        .map(|(k, v)| json!({"path": k, "value": v}))
        .collect();
    let p = json!({"edits": edits, "dry_run": flags.dry_run});
    ("set_config_values".into(), p, None)
}

/// Mirrors `apoth`'s `parse_pairs`: same split, same wording, same duplicate check.
fn parse_pairs(pos: &[String]) -> Result<Vec<(String, String)>, String> {
    let Some(first) = pos.first() else {
        return Err("needs key=value".into());
    };
    let pairs: Vec<(String, String)> = if first.contains('=') {
        let mut v = Vec::with_capacity(pos.len());
        for a in pos {
            let Some((k, val)) = a.split_once('=') else {
                return Err(format!("`{a}` is not key=value (quote a value that has spaces)"));
            };
            v.push((k.to_owned(), val.to_owned()));
        }
        v
    } else if pos.len() >= 2 {
        vec![(first.clone(), pos[1..].join(" "))]
    } else {
        return Err(format!("`{first}` needs a value: {first}=VALUE"));
    };
    for (i, (k, _)) in pairs.iter().enumerate() {
        if k.is_empty() {
            return Err("a pair has an empty key".into());
        }
        if pairs[..i].iter().any(|(p, _)| p == k) {
            return Err(format!("`{k}` is given twice"));
        }
    }
    Ok(pairs)
}

fn request(method: &str, params: Value) -> String {
    let mut req = json!({"jsonrpc": "2.0", "id": 1, "method": method});
    if !params.is_null() {
        req["params"] = params;
    }
    req.to_string()
}

fn call(mut stream: UnixStream, method: &str, params: Value) -> Result<Value, String> {
    let line = request(method, params);
    stream
        .write_all(format!("{line}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut buf = String::new();
    if reader.read_line(&mut buf).map_err(|e| e.to_string())? == 0 {
        return Err("the compositor closed the connection without replying".into());
    }
    let v: Value = serde_json::from_str(&buf).map_err(|e| e.to_string())?;
    if let Some(err) = v.get("error") {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("error");
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
        return Err(format!("{msg} (code {code})"));
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// Subscribe and print events one JSON object per line, forever. Line-buffered
/// so `ec-ctl watch | while read` works.
fn watch(mut stream: UnixStream, params: Value) -> ExitCode {
    let line = request("subscribe", params);
    if let Err(e) = stream.write_all(format!("{line}\n").as_bytes()) {
        eprintln!("ec-ctl: {e}");
        return ExitCode::FAILURE;
    }
    let reader = BufReader::new(stream);
    let mut stdout = std::io::stdout();
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(err) = v.get("error") {
            eprintln!("ec-ctl: {err}");
            return ExitCode::FAILURE;
        }
        // The reply to `subscribe` itself is only interesting on a terminal.
        if v.get("result").is_some() {
            if std::io::stdout().is_terminal() {
                eprintln!("subscribed: {}", v["result"]);
            }
            continue;
        }
        let _ = writeln!(stdout, "{}", v.get("params").unwrap_or(&v));
        let _ = stdout.flush();
    }
    ExitCode::SUCCESS
}

fn s(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) => "-".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// The one-line form of a value: strings bare, lists space-joined, null as `-`.
fn scalar_str(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(scalar_str).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

fn print_config_list(rows: &[Value], changed: bool) {
    println!("{:<34} {:<7} {:<20} FLAGS", "SETTING", "FILE", "VALUE");
    for r in rows {
        if changed && r.get("source").is_none_or(Value::is_null) {
            continue;
        }
        let mut flags = Vec::new();
        if r["readable"] == Value::Bool(false) {
            flags.push("unreadable");
        }
        if r["writable"] == Value::Bool(false) {
            flags.push("read-only");
        }
        if !r.get("source").is_none_or(Value::is_null) {
            flags.push("set");
        }
        println!(
            "{:<34} {:<7} {:<20} {}",
            s(r, "path"),
            s(r, "file"),
            scalar_str(r.get("value").unwrap_or(&Value::Null)),
            flags.join(",")
        );
    }
}

fn print_config_key(rows: &[Value]) {
    let Some(r) = rows.first() else {
        eprintln!("no such setting");
        return;
    };
    println!("{}", s(r, "path"));
    println!("  file      {}", s(r, "file"));
    println!("  type      {}", s(r, "type"));
    if !r.get("constraints").is_none_or(Value::is_null) {
        println!("  allows    {}", r["constraints"]);
    }
    println!(
        "  value     {}",
        scalar_str(r.get("value").unwrap_or(&Value::Null))
    );
    println!(
        "  default   {}",
        scalar_str(r.get("default").unwrap_or(&Value::Null))
    );
    println!("  source    {}", s(r, "source"));
    println!("  reload    {}", s(r, "reload"));
    println!(
        "  writable  {}",
        if r["writable"] == Value::Bool(true) {
            "yes"
        } else {
            "no"
        }
    );
    println!("  {}", s(r, "doc"));
}

/// `ec-ctl addons`: one line per add-on, then the hooks that are on
/// (ADR 0066). A string so the format is testable without a socket.
fn addons_text(result: &Value) -> String {
    let join = |v: &Value| {
        let names: Vec<&str> = v
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(",")
        }
    };
    let mut out = String::new();
    let empty = Vec::new();
    let list = result["addons"].as_array().unwrap_or(&empty);
    if list.is_empty() {
        out.push_str("no add-ons installed\n");
    }
    for a in list {
        let capture = if a["capture_requested"] == Value::Bool(true) {
            "  capture: requested"
        } else {
            ""
        };
        out.push_str(&format!(
            "{:<16} {:<20} hooks: {}{capture}\n",
            s(a, "id"),
            s(a, "name"),
            join(&a["hooks"])
        ));
    }
    out.push_str(&format!("hooks on: {}\n", join(&result["hooks_on"])));
    out
}

fn print_table(table: Table, result: &Value) {
    // The config verbs answer with an object, not a bare array.
    match table {
        Table::Config { changed } => {
            return print_config_list(result["keys"].as_array().unwrap_or(&Vec::new()), changed)
        }
        Table::ConfigKey => return print_config_key(result["keys"].as_array().unwrap_or(&Vec::new())),
        Table::ConfigValue => {
            let empty = Vec::new();
            let rows = result["keys"].as_array().unwrap_or(&empty);
            match rows.first() {
                Some(r) => println!("{}", scalar_str(r.get("value").unwrap_or(&Value::Null))),
                None => eprintln!("no such setting"),
            }
            return;
        }
        Table::Widgets => {
            println!("{:<16} {:<7} {:<40} ICON", "NAME", "KIND", "WHAT");
            for w in result["collections"]["widget"].as_array().unwrap_or(&Vec::new()) {
                let what = match w["kind"].as_str() {
                    Some("source") => format!("{} {}", s(w, "source"), s(w, "format")),
                    Some("exec") => format!("{} every {}ms", scalar_str(&w["exec"]), s(w, "interval-ms")),
                    _ => scalar_str(&w["exec"]),
                };
                println!(
                    "{:<16} {:<7} {:<40} {}",
                    s(w, "name"),
                    s(w, "kind"),
                    what,
                    s(w, "icon")
                );
            }
            return;
        }
        Table::Wallpapers => {
            println!("{:<12} {:<8} {:<11} PATH", "OUTPUT", "MODE", "COLOR");
            for w in result["collections"]["wallpaper.output"]
                .as_array()
                .unwrap_or(&Vec::new())
            {
                println!(
                    "{:<12} {:<8} {:<11} {}",
                    s(w, "output"),
                    s(w, "mode"),
                    s(w, "color"),
                    s(w, "path")
                );
            }
            return;
        }
        Table::Addons => {
            print!("{}", addons_text(result));
            return;
        }
        Table::Graphics => {
            print!("{}", graphics_text(&result["graphics"]));
            return;
        }
        Table::ConfigCheck => {
            if result["valid"] == Value::Bool(true) {
                println!("ok");
                return;
            }
            for e in result["errors"].as_array().unwrap_or(&Vec::new()) {
                println!(
                    "{}:{}:{}: {}",
                    s(e, "file"),
                    s(e, "line"),
                    s(e, "col"),
                    s(e, "message")
                );
            }
            return;
        }
        _ => {}
    }
    let Some(rows) = result.as_array() else {
        println!("{result}");
        return;
    };
    match table {
        Table::Outputs => {
            println!("{:<4} {:<12} {:<11} {:<6} STATE", "ID", "NAME", "MODE", "SCALE");
            for r in rows {
                let mode = match r.get("mode") {
                    Some(m) if m.is_object() => {
                        format!("{}x{}", s(m, "width"), s(m, "height"))
                    }
                    _ => "-".into(),
                };
                let mut state = Vec::new();
                if r["enabled"] == Value::Bool(false) {
                    state.push("disabled");
                }
                if r["powered"] == Value::Bool(false) {
                    state.push("dpms-off");
                }
                if r["focused"] == Value::Bool(true) {
                    state.push("focused");
                }
                if r["virtual"] == Value::Bool(true) {
                    state.push("virtual");
                }
                println!(
                    "{:<4} {:<12} {:<11} {:<6} {}",
                    s(r, "id"),
                    s(r, "name"),
                    mode,
                    s(r, "scale"),
                    state.join(",")
                );
            }
        }
        Table::Workspaces => {
            println!("{:<4} {:<8} {:<8} ACTIVE", "WS", "OUTPUT", "WINDOWS");
            for r in rows {
                println!(
                    "{:<4} {:<8} {:<8} {}",
                    s(r, "index"),
                    s(r, "output_name"),
                    s(r, "windows"),
                    if r["active"] == Value::Bool(true) { "*" } else { "" }
                );
            }
        }
        Table::Config { .. }
        | Table::ConfigKey
        | Table::ConfigValue
        | Table::ConfigCheck
        | Table::Widgets
        | Table::Wallpapers
        | Table::Addons
        | Table::Graphics => {
            unreachable!("handled above")
        }
        Table::Windows => {
            println!(
                "{:<8} {:<4} {:<24} {:<8} TITLE",
                "HANDLE", "WS", "APP-ID", "TRUST"
            );
            for r in rows {
                println!(
                    "{:<8} {:<4} {:<24} {:<8} {}",
                    s(r, "handle"),
                    s(r, "workspace"),
                    s(r, "app_id"),
                    s(r, "trust"),
                    s(r, "title")
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(words: &[&str], flags: &Flags) -> Result<Parsed, String> {
        let args: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        parse(&args, flags)
    }

    #[test]
    fn key_hold_flags_map_to_press_key_actions() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["key", "--down", "l", "ctrl", "--timeout", "500"], &f).unwrap();
        assert_eq!(m, "press_key");
        assert_eq!(
            p,
            json!({"key": "l", "modifiers": ["ctrl"], "action": "down", "timeout_ms": 500})
        );
        let (_, p, _) = parsed(&["key", "--up", "l"], &f).unwrap();
        assert_eq!(p["action"], json!("up"));
        let (_, p, _) = parsed(&["key", "l", "ctrl"], &f).unwrap();
        assert!(p.get("action").is_none());
        assert!(parsed(&["key", "--down"], &f).is_err());
        assert!(parsed(&["key", "--down", "l", "--timeout", "soon"], &f).is_err());
    }

    #[test]
    fn physical_flags_reach_the_pointer_commands() {
        let f = Flags {
            physical: true,
            output: Some("DP-1".into()),
            ..Flags::default()
        };
        let (_, p, _) = parsed(&["click", "10", "20"], &f).unwrap();
        assert_eq!(p["physical"], json!(true));
        assert_eq!(p["output"], json!("DP-1"));
        let (_, p, _) = parsed(&["click", "10", "20"], &Flags::default()).unwrap();
        assert!(p.get("physical").is_none());
    }

    #[test]
    fn screenshot_maps_to_capture_screenshot() {
        let f = Flags::default();
        let (m, p, _) = parsed(
            &[
                "screenshot",
                "--window",
                "7",
                "--out",
                "/tmp/a.png",
                "--clipboard",
            ],
            &f,
        )
        .unwrap();
        assert_eq!(m, "capture_screenshot");
        assert_eq!(p, json!({"window": 7, "out": "/tmp/a.png", "clipboard": true}));
        let (_, p, _) = parsed(
            &["screenshot", "--region", "1", "2", "30", "40", "--out", "/x.png"],
            &f,
        )
        .unwrap();
        assert_eq!(p["width"], json!(30.0));
        // No --out: a unique absolute default, and no clipboard key.
        let (_, p, _) = parsed(&["screenshot"], &f).unwrap();
        assert!(p["out"].as_str().unwrap().starts_with('/'));
        assert!(p.get("clipboard").is_none());
        assert!(parsed(&["screenshot", "--window"], &f).is_err());
        assert!(parsed(&["screenshot", "--sideways"], &f).is_err());
    }

    #[test]
    fn drag_maps_to_drag_at_with_its_options() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["drag", "10", "20", "300", "40.5"], &f).unwrap();
        assert_eq!(m, "drag_at");
        assert_eq!(p, json!({"x": 10.0, "y": 20.0, "to_x": 300.0, "to_y": 40.5}));
        let (_, p, _) = parsed(
            &[
                "drag",
                "1",
                "2",
                "3",
                "4",
                "right",
                "shift",
                "--hold-ms",
                "800",
                "--steps",
                "3",
            ],
            &f,
        )
        .unwrap();
        assert_eq!(p["button"], "right");
        assert_eq!(p["modifiers"], json!(["shift"]));
        assert_eq!((p["hold_ms"].clone(), p["steps"].clone()), (json!(800), json!(3)));
        assert!(parsed(&["drag", "1", "2", "3"], &f).is_err());
        assert!(parsed(&["drag", "1", "2", "3", "4", "--hold-ms"], &f).is_err());
        assert!(parsed(&["drag", "1", "2", "3", "4", "sideways"], &f).is_err());
    }

    #[test]
    fn lock_maps_to_lock_session_and_status_to_get_lock_state() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["lock"], &f).unwrap();
        assert_eq!((m.as_str(), p), ("lock_session", json!({})));
        let (m, p, _) = parsed(&["lock", "--status"], &f).unwrap();
        assert_eq!((m.as_str(), p), ("get_lock_state", json!({})));
        assert!(parsed(&["lock", "--off"], &f).is_err());
    }

    #[test]
    fn desktop_verbs_map_to_their_methods() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["desktops"], &f).unwrap();
        assert_eq!((m.as_str(), p), ("get_desktop_grid", Value::Null));
        let (m, p, _) = parsed(&["desktop", "left"], &f).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("switch_desktop_direction", json!({"direction": "left"}))
        );
        assert!(parsed(&["desktop", "sideways"], &f).is_err());
        let (m, p, _) = parsed(&["menu", "7", "100", "200.5"], &f).unwrap();
        assert_eq!(m, "open_window_menu");
        assert_eq!(p, json!({"id": 7, "x": 100.0, "y": 200.5}));
        assert!(parsed(&["menu", "7"], &f).is_err());
    }

    #[test]
    fn preview_verbs_map_to_their_methods() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["preview", "7", "100", "770", "120", "30"], &f).unwrap();
        assert_eq!(m, "show_window_preview");
        assert_eq!(
            p,
            json!({"id": 7, "x": 100.0, "y": 770.0, "width": 120.0, "height": 30.0})
        );
        assert!(parsed(&["preview", "7", "100", "770", "120"], &f).is_err());
        assert!(parsed(&["preview", "7", "a", "770", "120", "30"], &f).is_err());
        let (m, p, _) = parsed(&["preview-hide"], &f).unwrap();
        assert_eq!((m.as_str(), p), ("hide_window_preview", Value::Null));
    }

    #[test]
    fn thumbs_verbs_map_to_their_methods() {
        let f = Flags::default();
        let (m, p, _) = parsed(
            &[
                "thumbs", "7", "1", "2", "30", "40", "9", "5", "6", "7", "8", "clip", "0", "0", "100", "90",
            ],
            &f,
        )
        .unwrap();
        assert_eq!(m, "show_window_thumbs");
        assert_eq!(
            p["cards"][1],
            json!({"handle": 9, "x": 5.0, "y": 6.0, "width": 7.0, "height": 8.0})
        );
        assert_eq!(
            p["clip"],
            json!({"x": 0.0, "y": 0.0, "width": 100.0, "height": 90.0})
        );
        assert!(parsed(&["thumbs"], &f).is_err());
        assert!(parsed(&["thumbs", "7", "1", "2", "30"], &f).is_err());
        assert!(parsed(&["thumbs", "7", "1", "2", "30", "40", "clip", "1"], &f).is_err());
        let (m, p, _) = parsed(&["thumbs-hide"], &f).unwrap();
        assert_eq!((m.as_str(), p), ("hide_window_thumbs", Value::Null));
    }

    #[test]
    fn nightlight_on_off_sets_only_the_enabled_key() {
        let f = Flags::default();
        let (m, p, _) = parsed(&["nightlight", "on"], &f).unwrap();
        assert_eq!(m, "set_config_value");
        assert_eq!(
            p,
            json!({"path": "night-light.enabled", "value": true, "dry_run": false})
        );
        let (_, p, _) = parsed(&["nightlight", "off"], &f).unwrap();
        assert_eq!(p["value"], json!(false));
        assert!(parsed(&["nightlight"], &f).is_err());
        assert!(parsed(&["nightlight", "toggle"], &f).is_err());
    }

    #[test]
    fn setup_reset_writes_only_setup_complete_false() {
        let (method, params, table) = parsed(&["setup", "reset"], &Flags::default()).unwrap();
        assert_eq!(method, "set_config_value");
        assert_eq!(
            params,
            json!({"path": "setup.complete", "value": false, "dry_run": false})
        );
        assert!(table.is_none());
    }

    #[test]
    fn setup_reset_honours_dry_run() {
        let flags = Flags {
            dry_run: true,
            ..Flags::default()
        };
        let (_, params, _) = parsed(&["setup", "reset"], &flags).unwrap();
        assert_eq!(params["dry_run"], json!(true));
    }

    #[test]
    fn setup_without_a_known_subcommand_is_refused() {
        assert!(parsed(&["setup"], &Flags::default()).is_err());
        assert!(parsed(&["setup", "wipe"], &Flags::default()).is_err());
    }

    fn run(args: &[&str]) -> Result<Parsed, String> {
        let args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        parse(&args, &Flags::default())
    }

    #[test]
    fn config_set_forms() {
        let want = json!({"path": "font.size", "value": "12", "dry_run": false});
        for a in [
            &["config", "set", "font.size=12"][..],
            &["set", "font.size=12"],
            &["config", "set", "font.size", "12"],
            &["set", "font.size", "12"],
        ] {
            let (m, p, _) = run(a).unwrap();
            assert_eq!((m.as_str(), p), ("set_config_value", want.clone()), "{a:?}");
        }
        let (_, p, _) = run(&["set", "font.family", "JetBrains", "Mono"]).unwrap();
        assert_eq!(p["value"], json!("JetBrains Mono"));
        let (_, p, _) = run(&["set", "a.b=x=y"]).unwrap();
        assert_eq!(p["value"], json!("x=y"));
        let (m, p, _) = run(&["set", "a.b=1", "c.d=true", "e.f=hi there"]).unwrap();
        assert_eq!(m, "set_config_values");
        assert_eq!(
            p,
            json!({"edits": [
                {"path": "a.b", "value": "1"},
                {"path": "c.d", "value": "true"},
                {"path": "e.f", "value": "hi there"},
            ], "dry_run": false})
        );
        let dry = Flags {
            dry_run: true,
            ..Flags::default()
        };
        let args: Vec<String> = ["set", "a=1", "b=2"].iter().map(|s| (*s).to_string()).collect();
        assert_eq!(parse(&args, &dry).unwrap().1["dry_run"], json!(true));
    }

    #[test]
    fn config_set_errors_and_aliases() {
        assert!(run(&["set"]).unwrap_err().starts_with("needs key=value"));
        assert!(run(&["set", "font.size"])
            .unwrap_err()
            .contains("needs a value: font.size=VALUE"));
        assert!(run(&["set", "a=1", "b"])
            .unwrap_err()
            .contains("`b` is not key=value"));
        assert!(run(&["set", "a=1", "a=2"])
            .unwrap_err()
            .contains("`a` is given twice"));
        assert!(run(&["set", "=1"]).unwrap_err().contains("empty key"));
        assert!(run(&["config", "set"]).is_err());
        let (m, p, _) = run(&["unset", "font.size"]).unwrap();
        assert_eq!(
            (m.as_str(), p),
            (
                "set_config_value",
                json!({"path": "font.size", "value": null, "dry_run": false})
            )
        );
        let (m, p, _) = run(&["config", "unset", "a.b", "c.d"]).unwrap();
        assert_eq!(m, "set_config_values");
        assert_eq!(p["edits"][1], json!({"path": "c.d", "value": null}));
        assert!(run(&["unset"]).is_err());
        let (m, p, _) = run(&["get", "font.size"]).unwrap();
        assert_eq!(
            (m.as_str(), p),
            ("get_config", json!({"schema": false, "path": "font.size"}))
        );
        assert!(run(&["get"]).is_err());
    }

    #[test]
    fn agent_verbs_map_to_lifecycle_methods() {
        let (m, p, _) = run(&["agent", "pause", "3"]).unwrap();
        assert_eq!((m.as_str(), p), ("pause_agent", json!({"id": 3})));
        let (m, p, _) = run(&["agent", "revoke", "3"]).unwrap();
        assert_eq!((m.as_str(), p), ("revoke_grants", json!({"id": 3})));
        let (m, p, _) = run(&["agent", "terminate", "4"]).unwrap();
        assert_eq!((m.as_str(), p), ("terminate_agent", json!({"id": 4})));
        let args: Vec<String> = ["agent", "resume"].iter().map(|s| (*s).to_string()).collect();
        let (m, p, _) = parse(
            &args,
            &Flags {
                all: true,
                ..Flags::default()
            },
        )
        .unwrap();
        assert_eq!((m.as_str(), p), ("resume_agent", json!({"all": true})));
        assert!(run(&["agent", "pause"]).is_err());
        assert!(run(&["agent", "nuke", "1"]).is_err());
    }

    #[test]
    fn agent_install_sends_an_absolute_path() {
        let (m, p, _) = run(&["agent", "install", "/opt/pkg"]).unwrap();
        assert_eq!((m.as_str(), p), ("agent_install", json!({"path": "/opt/pkg"})));
        let (_, p, _) = run(&["agent", "install", "rel/pkg"]).unwrap();
        let sent = p["path"].as_str().unwrap();
        assert!(std::path::Path::new(sent).is_absolute() && sent.ends_with("rel/pkg"));
        assert!(run(&["agent", "install"]).is_err());
    }

    #[test]
    fn widget_verbs_build_collection_writes() {
        let (m, p, _) = run(&["config", "widget", "set", "w", "exec", "curl", "-s"]).unwrap();
        assert_eq!(m, "set_config_collection");
        assert_eq!(
            p,
            json!({"collection": "widget", "op": "upsert", "name": "w", "dry_run": false,
                   "entry": {"kind": "exec", "exec": ["curl", "-s"]}})
        );
        let (_, p, _) = run(&["config", "widget", "set", "c", "source", "usage.cpu", "{}%"]).unwrap();
        assert_eq!(
            p["entry"],
            json!({"kind": "source", "source": "usage.cpu", "format": "{}%"})
        );
        let (_, p, _) = run(&[
            "config",
            "widget",
            "set",
            "c",
            r#"{"kind":"stream","exec":["x"]}"#,
        ])
        .unwrap();
        assert_eq!(p["entry"]["kind"], "stream");
        let (_, p, _) = run(&["config", "widget", "rm", "c"]).unwrap();
        assert_eq!(p["op"], "remove");
        let (_, p, _) = run(&["config", "widget", "mv", "c", "2"]).unwrap();
        assert_eq!((p["op"].clone(), p["index"].clone()), (json!("move"), json!(2)));
        let (_, p, _) = run(&["config", "widget", "rename", "c", "d"]).unwrap();
        assert_eq!(p["new_name"], "d");
        let (m, _, t) = run(&["config", "widget", "list"]).unwrap();
        assert_eq!(m, "get_config");
        assert!(matches!(t, Some(Table::Widgets)));
        assert!(run(&["config", "widget", "set", "c"]).is_err());
        assert!(run(&["config", "widget", "mv", "c", "x"]).is_err());
        assert!(run(&["config", "widget", "rename", "c"]).is_err());
    }

    #[test]
    fn addons_lists_manifests_then_hooks() {
        let (m, p, t) = run(&["addons"]).unwrap();
        assert_eq!((m.as_str(), p), ("get_config", json!({})));
        assert!(matches!(t, Some(Table::Addons)));
        let reply = json!({
            "keys": [],
            "addons": [
                {"id": "hyperion", "name": "Hyperion", "hooks": ["taskbar-widgets"], "capture_requested": false},
                {"id": "oracle-eyes", "name": "Oracle Eyes",
                 "hooks": ["annotations", "region-select"], "capture_requested": true},
            ],
            "hooks_on": ["annotations", "region-select", "taskbar-widgets"],
        });
        assert_eq!(
            addons_text(&reply),
            "hyperion         Hyperion             hooks: taskbar-widgets\n\
             oracle-eyes      Oracle Eyes          hooks: annotations,region-select  capture: requested\n\
             hooks on: annotations,region-select,taskbar-widgets\n"
        );
        assert_eq!(
            addons_text(&json!({"keys": [], "addons": [], "hooks_on": []})),
            "no add-ons installed\nhooks on: none\n"
        );
    }
}

/// `ec-ctl graphics`: what is in force and what was recommended.
fn graphics_text(g: &Value) -> String {
    let st = |k: &str| g[k].as_str().unwrap_or("unknown");
    let mut out = format!(
        "in force:    {} ({})\nsetting:     {}\nrecommended: {}",
        st("effective"),
        st("description"),
        st("setting"),
        st("recommended"),
    );
    if let Some(r) = g["reason"].as_str() {
        out.push_str(&format!(" ({r})"));
    }
    if let Some(s) = g["stepped_down"].as_object() {
        out.push_str(&format!(
            "\nstepped down this session: {} to {}",
            s["from"].as_str().unwrap_or("?"),
            s["to"].as_str().unwrap_or("?")
        ));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod line_tests {
    use super::*;

    fn line(a: &[&str]) -> Line {
        split(a.iter().map(|s| (*s).to_string())).unwrap()
    }

    #[test]
    fn flags_are_taken_anywhere_before_free_text_and_double_dash() {
        let l = line(&["--json", "windows", "--socket", "/x"]);
        assert!(l.json && l.socket.as_deref() == Some("/x"));
        assert_eq!(l.words, ["windows"]);
        assert!(line(&["--json"]).words.is_empty());
        let l = line(&["type", "--", "--json"]);
        assert!(!l.json);
        assert_eq!(l.words, ["type", "--json"]);
        let l = line(&["type", "a", "--json", "--help", "--", "b"]);
        assert!(!l.json && !l.help);
        assert_eq!(l.words, ["type", "a", "--json", "--help", "--", "b"]);
        assert!(line(&["type", "--help"]).help);
        let l = line(&[
            "config",
            "widget",
            "set",
            "n",
            "exec",
            "--dry-run",
            "curl",
            "--json",
        ]);
        assert!(l.flags.dry_run && !l.json);
        assert_eq!(l.words[5..], ["curl", "--json"]);
        let tail = ["config", "widget", "set", "n", "exec", "curl", "--dry-run"];
        assert!(split(tail.map(String::from)).is_err());
        let l = line(&["config", "widget", "set", "n", "exec", "--", "curl", "--dry-run"]);
        assert!(!l.flags.dry_run);
        assert_eq!(l.words[5..], ["curl", "--dry-run"]);
    }

    #[test]
    fn output_set_and_wallpaper_and_review() {
        let run = |a: &[&str]| parse(&line(a).words, &Flags::default());
        let (m, p, _) = run(&[
            "output",
            "eDP-1",
            "set",
            "scale=1.5",
            "position=-10,0",
            "vrr=on",
            "enabled=off",
        ])
        .unwrap();
        assert_eq!(m, "set_output");
        assert_eq!(
            p,
            json!({"output": "eDP-1", "scale": 1.5, "position": {"x": -10, "y": 0},
                   "vrr": true, "enabled": false})
        );
        assert_eq!(
            run(&["output", "2", "set", "mode=1x1@60"]).unwrap().1["output"],
            2
        );
        for bad in [
            &["output", "1", "set"][..],
            &["output", "1", "set", "scale=x"],
            &["output", "1", "set", "vrr=true"],
            &["output", "1", "set", "gamma=1"],
            &["config", "wallpaper", "set", "DP-1", "size=1"],
            &["config", "add", "bar.pinned-apps"],
        ] {
            assert!(run(bad).is_err(), "{bad:?}");
        }
        let (m, p, _) = run(&["config", "wallpaper", "set", "DP-1", "mode=fit", "color="]).unwrap();
        assert_eq!(m, prepare::WALLPAPER_SET);
        assert_eq!(p["changes"], json!({"mode": "fit", "color": null}));
        let (m, p, _) = run(&["config", "widget", "review", "w"]).unwrap();
        assert_eq!((m.as_str(), p), ("review_widget", json!({"name": "w"})));
    }

    /// A shell's word splitting, as far as the examples need it.
    fn words(s: &str) -> Vec<String> {
        let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
        for c in s.chars() {
            match c {
                '\'' => quoted = !quoted,
                ' ' if !quoted => out.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
        }
        out.push(cur);
        out
    }

    /// Every example in the table is a command line this binary accepts.
    #[test]
    fn every_example_parses() {
        for cmd in table::COMMANDS {
            for example in cmd.examples {
                let l = split(words(example)).unwrap();
                let found = table::find(&l.words);
                if l.words[0] != "help" {
                    assert!(std::ptr::eq(found.unwrap(), cmd), "{example}");
                }
                // A forwarded command is parsed by its own program.
                if !cmd.forward.is_empty() {
                    continue;
                }
                for g in &l.given {
                    assert!(cmd.flags.iter().any(|f| f.name == *g), "{example}: {g}");
                }
                let local = ["help", "progress", "wait"].contains(&l.words[0].as_str())
                    || l.words.get(1).is_some_and(|w| w == "migrate");
                if !local {
                    parse(&l.words, &l.flags).unwrap_or_else(|e| panic!("{example}: {e}"));
                }
            }
        }
    }

    /// An example an agent copies must name real settings.
    #[test]
    fn example_settings_exist_in_the_schema() {
        use ec_abyss_config::schema;
        for cmd in table::COMMANDS {
            for example in cmd.examples {
                let l = split(words(example)).unwrap();
                if l.words[0] == "help" || l.words.get(1).is_some_and(|w| w == "widget") {
                    continue;
                }
                let Ok((method, p, _)) = parse(&l.words, &l.flags) else {
                    continue;
                };
                let edits = p["edits"].as_array().cloned().unwrap_or_else(|| vec![p.clone()]);
                if method.starts_with("set_config_value")
                    || method == prepare::LIST_EDIT
                    || method == "get_config"
                {
                    for path in edits.iter().filter_map(|e| e["path"].as_str()) {
                        assert!(schema::get_key(path).is_some(), "{example}: {path}");
                    }
                }
            }
        }
    }

    #[test]
    fn forwarded_groups_pass_their_words_through_untouched() {
        let w = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let (program, args) = forwarded(&w("--json boot set menu=on --dry-run"))
            .unwrap()
            .unwrap();
        assert_eq!(program, table::SETTINGS);
        assert_eq!(args, w("--json boot set menu=on --dry-run"));
        let (program, args) = forwarded(&w("--json account list")).unwrap().unwrap();
        assert_eq!(program, table::SECRET);
        assert_eq!(args, w("account list --json"));
        assert!(forwarded(&w("account remove a --kind api-key --dry-run")).is_err());
        assert!(forwarded(&w("--socket /x bluetooth on")).is_err());
        for stays in ["bluetooth", "bluetooth on --help", "help boot", "windows"] {
            assert_eq!(forwarded(&w(stays)).unwrap(), None, "{stays}");
        }
    }

    /// The other direction: every verb `parse` and its helpers match on is a
    /// word of some table row.
    #[test]
    fn every_dispatched_verb_is_in_the_table() {
        let src = include_str!("main.rs");
        let listed = |prefix: &[&str], verb: &str| {
            let mut w: Vec<String> = prefix.iter().map(|s| (*s).to_string()).collect();
            w.push(verb.to_string());
            !table::matching(&w).is_empty()
        };
        // (function, indent of its verb arms, words before them)
        for (start, end, indent, prefix) in [
            ("\nfn parse(", "\n}\n", 8, &[][..]),
            (
                "match a(1) {\n                \"\" |",
                "\"setup\" =>",
                16,
                &["config"][..],
            ),
            ("\nfn widget(", "\n}\n", 8, &["config", "widget"][..]),
            ("\nfn wallpaper(", "\n}\n", 8, &["config", "wallpaper"][..]),
        ] {
            let body = &src[src.find(start).unwrap()..];
            let body = &body[..body.find(end).unwrap()];
            let mut seen = 0;
            for l in body.lines() {
                let pad = l.len() - l.trim_start().len();
                let t = l.trim_start();
                if pad != indent || !(t.starts_with('"') || t.starts_with("verb @ (")) {
                    continue;
                }
                let Some((arm, _)) = t.split_once("=>") else {
                    continue;
                };
                // Odd pieces of a split on quotes are the literals.
                for verb in arm.split(" if ").next().unwrap().split('"').skip(1).step_by(2) {
                    // Nested value matches (`""`) are not verbs.
                    if verb.is_empty() {
                        continue;
                    }
                    assert!(listed(prefix, verb), "{prefix:?} {verb} is not in the table");
                    seen += 1;
                }
            }
            assert!(seen >= 3, "{start}: the scan found no verbs");
        }
    }
}

#[cfg(test)]
mod graphics_tests {
    use super::*;

    #[test]
    fn graphics_text_names_the_profile_and_reason() {
        let g = json!({"effective": "minimal", "description": "d", "setting": "auto",
            "recommended": "minimal", "reason": "software rendering",
            "stepped_down": {"from": "full", "to": "balanced"}});
        let t = graphics_text(&g);
        assert!(t.contains("in force:    minimal (d)"));
        assert!(t.contains("recommended: minimal (software rendering)"));
        assert!(t.contains("full to balanced"));
        assert!(graphics_text(&Value::Null).contains("unknown"));
    }
}
