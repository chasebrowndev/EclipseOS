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
mod progress;
mod wait;

const USAGE: &str = "\
ec-ctl — control the abyss compositor

  ec-ctl outputs [--all]         list outputs (--all includes virtual)
  ec-ctl workspaces              list workspaces
  ec-ctl windows                 list windows
  ec-ctl focused                 the focused window, per seat
  ec-ctl metrics                 frame timing and counters
  ec-ctl graphics                graphics profile in force, recommended for this PC and why (--json for all)
  ec-ctl dump                    everything, as JSON
  ec-ctl watch [EVENT...]        stream events until interrupted
  ec-ctl focus HANDLE            focus a window
  ec-ctl close HANDLE            ask a window to close
  ec-ctl float HANDLE on|off     set a window floating or tiled
  ec-ctl workspace N             switch to workspace N
  ec-ctl desktops                the desktop grid: shape, active desktop, window counts
  ec-ctl desktop left|right|up|down
                                      step along the desktop grid (mode \"de\" only)
  ec-ctl menu HANDLE X Y         open a window's menu at X Y (mode \"de\" only; works
                                      on a minimized window)
  ec-ctl preview HANDLE X Y W H  show a window's hover preview beside the rectangle
                                      X Y W H (mode \"de\" only)
  ec-ctl preview-hide            take the hover preview down
  ec-ctl thumbs HANDLE X Y W H [dim D] [HANDLE X Y W H [dim D] ...] [clip X Y W H]
                                      show live window thumbnails, each fitted into its
                                      slot, cut to the clip (mode \"de\" only)
  ec-ctl thumbs-hide             take the group thumbnails down
  ec-ctl move HANDLE N           move a window to workspace N
  ec-ctl output ID overscan SPEC set overscan: N, or top=N,left=N,...
  ec-ctl output ID calibrate [commit|cancel]
                                      drive the on-screen overscan calibration
  ec-ctl agents                  live agents, their state and grants
  ec-ctl agent pause|resume ID|--all
  ec-ctl agent terminate|revoke ID
                                      human lifecycle controls (owner uid only)
  ec-ctl agent install DIR       review and install an agent package from DIR
                                      (the decision is made in a compositor modal)
  ec-ctl reload                  re-read the config
  ec-ctl open-power              open the bar's power drawer
  ec-ctl lock                    run idle.lock-command (there is no unlock)
  ec-ctl lock --status           locked, pending, locker_alive
  ec-ctl nightlight on|off       set night-light.enabled (the schedule and
                                 temperature are `ec-ctl set night-light.*`)
  ec-ctl click X Y [left|right|middle] [COUNT]
  ec-ctl scroll X Y DX DY        scripted pointer input (needs misc { scripted-input })
  ec-ctl screenshot [--window H | --output NAME | --region X Y W H]
                    [--out PATH] [--clipboard]
                                 capture to a PNG and print its path (needs
                                 misc { scripted-input }); no clipboard unless asked
  ec-ctl drag X1 Y1 X2 Y2 [left|right|middle] [--steps N] [--hold-ms MS]
                                      press at X1 Y1, move to X2 Y2, release; with
                                      --hold-ms the button stays down that long
                                      (also ctrl|alt|shift|logo, held throughout)
  (click, scroll and drag also take --physical [--output NAME]: X Y are the pixels
   of that output's frame, as in a screenshot, not logical pixels)
  ec-ctl wait window|gone [--app-id ID] [--title TEXT] [--timeout MS]
  ec-ctl wait stable [--for MS] [--timeout MS]
                                 block until a window appears or goes, or the screen
                                 stops changing (prints the last capture; needs
                                 misc { scripted-input }); exit 1 on timeout
  ec-ctl key --down KEY [MOD...] [--timeout MS]
                                 hold the chord down while this command runs (10 s
                                 by default, 120 s at most); killing it, or
                                 ec-ctl key --up KEY, lets go at once
  ec-ctl type TEXT               scripted typing
  ec-ctl key NAME [ctrl|alt|shift|logo...]
                                      scripted key press by keysym name
  ec-ctl addons                  installed add-ons and the hooks they turn on
  ec-ctl config list [--changed] every setting, its value and its file
  ec-ctl config describe PATH    one setting: type, range, default, doc
  ec-ctl config get PATH         one setting's value, bare
  ec-ctl config set KEY=VALUE [KEY=VALUE...] | KEY VALUE
                                      write settings (abyss.kdl only); several pairs
                                      are one atomic write. `ec-ctl set` / `ec-ctl get`
                                      are shorthands. Errors exit 1, usage errors 2;
                                      --json prints {ok:false,error} on failure
  ec-ctl config validate         check a config file without applying it
  ec-ctl config migrate          split a legacy abyss.kdl into two files
                                      (--only widget-order: just append new built-in
                                      widgets to a pinned bar.widgets.order)
  ec-ctl config widget list      custom taskbar widgets (bar { widget … })
  ec-ctl config widget set NAME exec|stream ARGV0 [ARG...]
  ec-ctl config widget set NAME source SOURCE [FORMAT]
  ec-ctl config widget set NAME JSON
                                      create or replace a widget; JSON is the
                                      entry shape `config widget list --json` prints
  ec-ctl config widget rm NAME   delete it, and its custom:NAME ids
  ec-ctl config widget mv NAME INDEX
                                      move it to INDEX (0-based)
  ec-ctl config widget rename OLD NEW
                                      rename it, rewriting custom:OLD ids
  ec-ctl setup reset             clear setup.complete so ec-setup runs again
  ec-ctl progress start ID [--label L] [--total BYTES]
  ec-ctl progress set ID 0.4|40%|BYTES
  ec-ctl progress done ID
  ec-ctl progress list           work shown in the progress widget (its own
                                      per-user feed socket, not the compositor's)
  ec-ctl call METHOD [JSON]      raw JSON-RPC, for anything not above

Options:
  --json          print the raw result even for the table commands
  --file abyss|policy   which config file a config verb is about
  --changed       config list: only settings that differ from the default
  --dry-run       config set/widget/migrate, setup reset: say what would happen, write nothing
  --socket PATH
";

fn main() -> ExitCode {
    // Restore the default SIGPIPE so `ec-ctl windows | head` exits quietly
    // instead of panicking on a closed stdout.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut socket = None;
    let mut raw = false;
    let mut flags = Flags::default();
    args.retain(|a| match a.as_str() {
        "--json" => {
            raw = true;
            false
        }
        "--all" => {
            flags.all = true;
            false
        }
        "--changed" => {
            flags.changed = true;
            false
        }
        "--dry-run" => {
            flags.dry_run = true;
            false
        }
        "--physical" => {
            flags.physical = true;
            false
        }
        _ => true,
    });
    if let Some(i) = args.iter().position(|a| a == "--file") {
        if i + 1 >= args.len() {
            eprintln!("--file needs abyss or policy");
            return ExitCode::FAILURE;
        }
        flags.file = Some(args.remove(i + 1));
        args.remove(i);
    }
    // `screenshot` has its own `--output`; elsewhere it names the frame that
    // `--physical` coordinates are pixels of.
    if args[0] != "screenshot" {
        if let Some(i) = args.iter().position(|a| a == "--output") {
            if i + 1 >= args.len() {
                eprintln!("--output needs an output name");
                return ExitCode::FAILURE;
            }
            flags.output = Some(args.remove(i + 1));
            args.remove(i);
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--only") {
        if i + 1 >= args.len() {
            eprintln!("--only needs widget-order");
            return ExitCode::FAILURE;
        }
        flags.only = Some(args.remove(i + 1));
        args.remove(i);
    }
    if let Some(i) = args.iter().position(|a| a == "--socket") {
        if i + 1 >= args.len() {
            eprintln!("--socket needs a path");
            return ExitCode::FAILURE;
        }
        socket = Some(args.remove(i + 1));
        args.remove(i);
    }
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" || args[0] == "help" {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    // `progress` talks to the per-user progress feed, not the compositor.
    if args[0] == "progress" {
        return progress::run(&args[1..]);
    }

    // `wait` polls the compositor until a condition holds.
    if args[0] == "wait" {
        let path = socket.unwrap_or_else(default_socket);
        return match wait::run(&args[1..], &path) {
            Ok(out) => {
                println!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ec-ctl: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // `config migrate` never touches the socket: it edits the files in place,
    // and one of them is `policy.kdl`, which the socket may never write
    // (COMP-13 §1.3). It must also work with the compositor stopped.
    if args[0] == "config" && args.get(1).map(String::as_str) == Some("migrate") {
        let only_widget_order = match flags.only.as_deref() {
            None => false,
            Some("widget-order") => true,
            Some(other) => {
                eprintln!("ec-ctl: --only takes widget-order, not {other}");
                return ExitCode::FAILURE;
            }
        };
        return match migrate::run(flags.dry_run, only_widget_order) {
            Ok(report) => {
                print!("{report}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ec-ctl: {e}");
                ExitCode::FAILURE
            }
        };
    }

    let (method, params, table) = match parse(&args, &flags) {
        Ok(v) => v,
        Err(e) => {
            if raw {
                println!("{}", json!({"ok": false, "error": e}));
            } else {
                eprintln!("ec-ctl: {e}");
            }
            return ExitCode::from(2);
        }
    };

    let path = socket.unwrap_or_else(default_socket);
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("ec-ctl: {path}: {e}");
            eprintln!("is abyss running, and is this the same session?");
            return ExitCode::FAILURE;
        }
    };

    if method == "subscribe" {
        return watch(stream, params);
    }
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
                    Err(e) => {
                        eprintln!("ec-ctl: {e}");
                        ExitCode::FAILURE
                    }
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
            ExitCode::SUCCESS
        }
        Err(e) => {
            if raw {
                println!("{}", json!({"ok": false, "error": e}));
            } else {
                eprintln!("ec-ctl: {e}");
            }
            ExitCode::FAILURE
        }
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
            let id = num(1)?;
            match a(2) {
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
                "unset" => {
                    need_path("unset")?;
                    return Err(
                        "unset is not available: the control socket has no reset-to-default method; \
                         edit the file, or `set KEY=VALUE` with the default"
                            .into(),
                    );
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
        other => return Err(format!("unknown command {other:?}; try --help")),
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
/// rejected pair writes nothing.
fn config_set(words: &[String], flags: &Flags) -> Result<(String, Value, Option<Table>), String> {
    const USE: &str = "usage: ec-ctl set KEY=VALUE [KEY=VALUE...] | KEY VALUE";
    let pairs = parse_pairs(words).map_err(|m| format!("{m}\n{USE}"))?;
    if let [(k, v)] = pairs.as_slice() {
        let p = json!({"path": k, "value": scalar(v), "dry_run": flags.dry_run});
        return Ok(("set_config_value".into(), p, None));
    }
    let edits: Vec<Value> = pairs
        .iter()
        .map(|(k, v)| json!({"path": k, "value": scalar(v)}))
        .collect();
    let p = json!({"edits": edits, "dry_run": flags.dry_run});
    Ok(("set_config_values".into(), p, None))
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

/// A `config set` value, as JSON. Bare `true`/`false` and numbers go over the
/// wire as themselves; everything else is a string. The compositor coerces
/// against the key's declared type either way — this only decides what a shell
/// word looks like before it gets there, so `set … 0.5` is a float and
/// `set … "0.5"` is not something the shell can express differently.
fn scalar(raw: &str) -> Value {
    match raw {
        "true" | "false" => json!(raw == "true"),
        _ => match raw.parse::<i64>() {
            Ok(n) => json!(n),
            Err(_) => match raw.parse::<f64>() {
                Ok(f) => json!(f),
                Err(_) => json!(raw),
            },
        },
    }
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
        let want = json!({"path": "font.size", "value": 12, "dry_run": false});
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
                {"path": "a.b", "value": 1},
                {"path": "c.d", "value": true},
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
        assert!(run(&["unset", "font.size"])
            .unwrap_err()
            .contains("no reset-to-default"));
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
