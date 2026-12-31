// SPDX-License-Identifier: AGPL-3.0-only
//! The command table and the parser. The table is the only list of commands:
//! dispatch, `--help` and `help --json` all read it, so they cannot drift.

use serde_json::{json, Value};

use crate::{radio, system, terminal, Fail, Res};

/// A parsed command line, the command's own words removed.
#[derive(Debug, Default)]
pub struct Args {
    pub pos: Vec<String>,
    opts: Vec<(&'static str, String)>,
    pub json: bool,
    pub dry_run: bool,
}

impl Args {
    pub fn flag(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| *n == name)
    }

    /// The last value given to `name`.
    pub fn opt(&self, name: &str) -> Option<&str> {
        self.all(name).last().copied()
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        self.opts
            .iter()
            .filter(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    /// Exactly `N` positionals.
    pub fn exactly<const N: usize>(&self) -> Result<[&str; N], Fail> {
        let got: Vec<&str> = self.pos.iter().map(String::as_str).collect();
        got.try_into()
            .map_err(|_| Fail::Usage(format!("expected {N} argument(s), got {}", self.pos.len())))
    }
}

/// An option a command takes; `value` is whether a word follows it.
pub struct Flag {
    pub name: &'static str,
    pub value: bool,
}

const fn switch(name: &'static str) -> Flag {
    Flag { name, value: false }
}

const fn takes(name: &'static str) -> Flag {
    Flag { name, value: true }
}

pub struct Cmd {
    /// The words that name it, `bluetooth pair`.
    pub path: &'static str,
    pub args: &'static str,
    pub about: &'static str,
    /// A whole command line, after `ec-settingsctl`.
    pub example: &'static str,
    pub mutates: bool,
    pub flags: &'static [Flag],
    /// Arguments are handed on unparsed (`apoth config`).
    pub raw: bool,
    pub run: fn(&Args) -> Res,
}

macro_rules! cmd {
    ($path:literal, $args:literal, $about:literal, $example:literal, $mutates:literal, $flags:expr, $run:expr) => {
        Cmd {
            path: $path,
            args: $args,
            about: $about,
            example: $example,
            mutates: $mutates,
            flags: $flags,
            raw: false,
            run: $run,
        }
    };
}

macro_rules! apoth {
    ($path:literal, $args:literal, $about:literal, $example:literal, $mutates:literal, $run:expr) => {
        Cmd {
            path: $path,
            args: $args,
            about: $about,
            example: $example,
            mutates: $mutates,
            flags: &[],
            raw: true,
            run: $run,
        }
    };
}

const TABLE_FLAG: &[Flag] = &[takes("--table")];

pub const COMMANDS: &[Cmd] = &[
    cmd!("bluetooth list", "", "The radio and every known or nearby device (needs ec-bluetoothd).",
        "bluetooth list --json", false, &[], radio::bt_list),
    cmd!("bluetooth on", "", "Power the Bluetooth radio on.", "bluetooth on", true, &[], radio::bt_on),
    cmd!("bluetooth off", "", "Power the Bluetooth radio off.", "bluetooth off", true, &[], radio::bt_off),
    cmd!("bluetooth scan", "[--seconds N]", "Look for nearby devices (default 10 s, at most 120), then list.",
        "bluetooth scan --seconds 15", true, &[takes("--seconds")], radio::bt_scan),
    cmd!("bluetooth pair", "ADDR", "Pair, trust and connect. A device that wants a PIN needs a person at the screen.",
        "bluetooth pair AA:BB:CC:DD:EE:FF", true, &[], radio::bt_pair),
    cmd!("bluetooth connect", "ADDR", "Connect a paired device.",
        "bluetooth connect AA:BB:CC:DD:EE:FF", true, &[], radio::bt_connect),
    cmd!("bluetooth disconnect", "ADDR", "Disconnect a device and do not reconnect it.",
        "bluetooth disconnect AA:BB:CC:DD:EE:FF", true, &[], radio::bt_disconnect),
    cmd!("bluetooth forget", "ADDR", "Remove a device and its pairing.",
        "bluetooth forget AA:BB:CC:DD:EE:FF", true, &[], radio::bt_forget),
    cmd!("network wifi list", "", "Saved wifi networks and the current link.",
        "network wifi list --json", false, &[], radio::wifi_list),
    cmd!("network wifi show", "SSID", "One saved network, with the link's readings if it is the current one.",
        "network wifi show HomeNet", false, &[], radio::wifi_show),
    cmd!("network wifi forget", "SSID", "Delete a saved wifi network.",
        "network wifi forget HomeNet", true, &[], radio::wifi_forget),
    cmd!("boot get", "", "The startup screen's settings.", "boot get", false, &[], system::boot_get),
    cmd!("boot set", "KEY=VALUE...", "Set menu, messages or palette to on or off (polkit prompt).",
        "boot set menu=on messages=off", true, &[], system::boot_set),
    cmd!("boot reset", "", "Startup settings back to the default (polkit prompt).",
        "boot reset", true, &[], system::boot_reset),
    cmd!("login get", "", "The login screen's settings.", "login get --json", false, &[], system::login_get),
    cmd!("login set", "KEY=VALUE...",
        "wallpaper=PATH|none, theme=current|none, greeting=TEXT, clock=24h|12h|24h-date|12h-date|default, layout=FILE|-|default (polkit prompt).",
        "login set clock=24h greeting=Welcome", true, &[], system::login_set),
    cmd!("login reset", "", "The shipped login screen (polkit prompt).", "login reset", true, &[], system::login_reset),
    cmd!("lock-layout get", "", "Where the tiles sit on the lock screen.", "lock-layout get", false, &[], system::lock_get),
    cmd!("lock-layout set", "FILE|-", "Store a lock screen layout from a file or stdin.",
        "lock-layout set layout.txt", true, &[], system::lock_set),
    cmd!("lock-layout reset", "", "The built-in lock screen layout.", "lock-layout reset", true, &[], system::lock_reset),
    cmd!("updates check", "", "Ask the package database what is pending.", "updates check --json", false, &[],
        system::updates_check),
    cmd!("updates apply", "--reboot", "Upgrade all packages, then reboot (polkit prompt). Save your work first.",
        "updates apply --reboot", true, &[switch("--reboot")], system::updates_apply),
    cmd!("updates status", "", "This build's version and whether an upgrade is running.", "updates status", false, &[],
        system::updates_status),
    cmd!("history clear", "", "Forget what the launcher and settings search remember.",
        "history clear", true, &[], system::history_clear),
    cmd!("animations list", "", "The preset, pack presets and overridden events.", "animations list", false, &[],
        system::anim_list),
    cmd!("animations preset", "NAME", "Choose a preset and clear every per-event override.",
        "animations preset lively", true, &[], system::anim_preset),
    cmd!("animations pack", "NAME", "Choose an add-on pack's preset.", "animations pack mypack", true, &[],
        system::anim_pack),
    cmd!("animations reset", "[EVENT|--all]", "Remove one event's override, or all of them.",
        "animations reset window-open", true, &[switch("--all")], system::anim_reset),
    cmd!("terminal bind list", "[--table T]", "Key binds, numbered for set, rm and mv.",
        "terminal bind list", false, TABLE_FLAG, terminal::bind_list),
    cmd!("terminal bind add", "[--table T] CHORD ACTION... [--mode M] [--no-repeat] [--release] [--global] [--performable] [--unbind]",
        "Add a bind; each ACTION is one quoted argument.",
        "terminal bind add ctrl+shift+t tab.new", true,
        &[takes("--table"), takes("--mode"), switch("--no-repeat"), switch("--release"), switch("--global"),
          switch("--performable"), switch("--unbind")], terminal::bind_add),
    cmd!("terminal bind set", "[--table T] INDEX [--chord C] [--action A]... [--mode M] [--repeat on|off] [--release on|off] [--global on|off] [--performable on|off] [--unbind on|off]",
        "Change a bind; --action replaces all its actions.",
        "terminal bind set 0 --chord ctrl+shift+y", true,
        &[takes("--table"), takes("--chord"), takes("--action"), takes("--mode"), takes("--repeat"),
          takes("--release"), takes("--global"), takes("--performable"), takes("--unbind")], terminal::bind_set),
    cmd!("terminal bind rm", "[--table T] INDEX", "Remove a bind.", "terminal bind rm 0", true, TABLE_FLAG,
        terminal::bind_rm),
    cmd!("terminal bind mv", "[--table T] INDEX up|down", "Move a bind one place.", "terminal bind mv 1 up", true,
        TABLE_FLAG, terminal::bind_mv),
    cmd!("terminal table list", "", "Key tables.", "terminal table list", false, &[], terminal::table_list),
    cmd!("terminal table add", "NAME", "Add an empty key table.", "terminal table add leader", true, &[],
        terminal::table_add),
    cmd!("terminal table rm", "NAME", "Remove a key table and its binds.", "terminal table rm leader", true, &[],
        terminal::table_rm),
    cmd!("terminal rule list", "", "Rules, in the order they run.", "terminal rule list", false, &[],
        terminal::rule_list),
    cmd!("terminal rule add", "NAME --on EVENT [--where EXPR] --do ACTION... [--allow-input] [--allow-spawn]",
        "Add a rule.", "terminal rule add bell-note --on bell --do 'notify title=ding'", true,
        &[takes("--on"), takes("--where"), takes("--do"), switch("--allow-input"), switch("--allow-spawn")],
        terminal::rule_add),
    cmd!("terminal rule set", "NAME [--name NEW] [--on EVENT] [--where EXPR] [--do ACTION]... [--allow-input on|off] [--allow-spawn on|off]",
        "Change a rule; --do replaces all its actions.", "terminal rule set bell-note --on bell", true,
        &[takes("--name"), takes("--on"), takes("--where"), takes("--do"), takes("--allow-input"),
          takes("--allow-spawn")], terminal::rule_set),
    cmd!("terminal rule rm", "NAME", "Remove a rule.", "terminal rule rm bell-note", true, &[], terminal::rule_rm),
    cmd!("terminal rule mv", "NAME up|down", "Move a rule one place.", "terminal rule mv bell-note up", true, &[],
        terminal::rule_mv),
    cmd!("terminal profile list", "", "Profiles in the user file.", "terminal profile list", false, &[],
        terminal::profile_list),
    cmd!("terminal profile add", "NAME [--inherits P] [--sticky] [--match JSON]... [--key PATH=VALUE]...",
        "Add a profile. A match is JSON with host, job, user, path.",
        "terminal profile add work --match '{\"host\":\"*.corp\"}'", true,
        &[takes("--inherits"), switch("--sticky"), takes("--match"), takes("--key")], terminal::profile_add),
    cmd!("terminal profile set", "NAME [--inherits P] [--sticky on|off] [--match JSON]... [--no-match] [--key PATH=VALUE]... [--unset-key PATH]...",
        "Change a profile; --match replaces all matches, --inherits '' clears the parent.",
        "terminal profile set work --sticky on", true,
        &[takes("--inherits"), takes("--sticky"), takes("--match"), switch("--no-match"), takes("--key"),
          takes("--unset-key")], terminal::profile_set),
    cmd!("terminal profile rm", "NAME", "Remove a profile.", "terminal profile rm work", true, &[],
        terminal::profile_rm),
    cmd!("terminal profile mv", "NAME up|down", "Move a profile one place.", "terminal profile mv work up", true, &[],
        terminal::profile_mv),
    cmd!("terminal open list", "", "Open-with rules.", "terminal open list", false, &[], terminal::open_list),
    cmd!("terminal open apps", "[MIME]", "Installed apps and the types they declare.",
        "terminal open apps image/png", false, &[], terminal::open_apps),
    cmd!("terminal open add", "MIME HANDLER [PLACEMENT]",
        "HANDLER is apoth-icat, apoth-play, opener or a .desktop id; PLACEMENT float, inline or window.",
        "terminal open add 'image/*' apoth-icat float", true, &[], terminal::open_add),
    cmd!("terminal open set", "MIME [--mime NEW] [--handler H] [--placement P]", "Change an open-with rule.",
        "terminal open set 'image/*' --placement window", true,
        &[takes("--mime"), takes("--handler"), takes("--placement")], terminal::open_set),
    cmd!("terminal open rm", "MIME", "Remove an open-with rule.", "terminal open rm 'image/*'", true, &[],
        terminal::open_rm),
    apoth!("terminal get", "KEY", "A plain terminal setting (`apoth config get`).", "terminal get font.size", false,
        terminal::plain_get),
    apoth!("terminal set", "KEY=VALUE...", "Write plain terminal settings (`apoth config set`).",
        "terminal set font.size=13", true, terminal::plain_set),
    apoth!("terminal unset", "KEY", "Back to the default (`apoth config unset`).", "terminal unset font.size", true,
        terminal::plain_unset),
    apoth!("terminal add", "KEY ITEM", "Add to a list setting (`apoth config add`).",
        "terminal add font.fallback Iosevka", true, terminal::plain_add),
    apoth!("terminal remove", "KEY ITEM", "Remove from a list setting (`apoth config remove`).",
        "terminal remove font.fallback Iosevka", true, terminal::plain_remove),
];

/// The command `words` starts with, and how many words name it.
pub fn find(words: &[String]) -> Option<(&'static Cmd, usize)> {
    COMMANDS.iter().find_map(|c| {
        let path: Vec<&str> = c.path.split(' ').collect();
        (words.len() >= path.len() && path.iter().zip(words).all(|(p, w)| p == w)).then_some((c, path.len()))
    })
}

/// Parse the words after a command's own.
pub fn parse(cmd: &Cmd, words: &[String]) -> Result<Args, Fail> {
    let mut out = Args::default();
    let mut it = words.iter();
    let mut literal = false;
    while let Some(w) = it.next() {
        if literal {
            out.pos.push(w.clone());
            continue;
        }
        match w.as_str() {
            "--json" => out.json = true,
            "--dry-run" => out.dry_run = true,
            "--" if !cmd.raw => literal = true,
            _ if cmd.raw || !w.starts_with("--") => out.pos.push(w.clone()),
            _ => {
                let (name, inline) = match w.split_once('=') {
                    Some((n, v)) => (n, Some(v.to_owned())),
                    None => (w.as_str(), None),
                };
                let flag = cmd
                    .flags
                    .iter()
                    .find(|f| f.name == name)
                    .ok_or_else(|| Fail::Usage(format!("unknown option {name}")))?;
                let value = match (flag.value, inline) {
                    (true, Some(v)) => v,
                    (true, None) => it
                        .next()
                        .cloned()
                        .ok_or_else(|| Fail::Usage(format!("{name} needs a value")))?,
                    (false, None) => String::new(),
                    (false, Some(_)) => return Err(Fail::Usage(format!("{name} takes no value"))),
                };
                out.opts.push((flag.name, value));
            }
        }
    }
    Ok(out)
}

fn help_text(under: &[String]) -> String {
    let prefix = under.join(" ");
    let hit = |c: &&Cmd| prefix.is_empty() || c.path == prefix || c.path.starts_with(&format!("{prefix} "));
    let mut out = String::from("ec-settingsctl: the Settings app's actions on the command line\n\n");
    for c in COMMANDS.iter().filter(hit) {
        out.push_str(&format!(
            "  {} {}\n      {}\n      e.g. ec-settingsctl {}\n",
            c.path, c.args, c.about, c.example
        ));
    }
    out.push_str("\nEvery command takes --json; every mutation takes --dry-run. `help --json` lists all.\n");
    out
}

pub fn help_json() -> Value {
    let commands: Vec<Value> = COMMANDS
        .iter()
        .map(|c| {
            json!({
                "command": c.path,
                "args": c.args,
                "description": c.about,
                "example": format!("ec-settingsctl {}", c.example),
                "mutates": c.mutates,
            })
        })
        .collect();
    json!({ "commands": commands })
}

/// The words that are command names, before any option: what help is about.
fn topic(words: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words {
        if w.starts_with('-') || w == "help" {
            continue;
        }
        out.push(w.clone());
        let p = out.join(" ");
        if !COMMANDS
            .iter()
            .any(|c| c.path == p || c.path.starts_with(&format!("{p} ")))
        {
            out.pop();
            break;
        }
    }
    out
}

fn dispatch(argv: &[String]) -> Res {
    let asks_help = argv.first().is_none_or(|w| w == "help")
        || argv
            .iter()
            .take_while(|w| *w != "--")
            .any(|w| w == "--help" || w == "-h");
    if asks_help {
        let under = topic(argv);
        let json = if under.is_empty() {
            help_json()
        } else {
            let p = under.join(" ");
            let mut all = help_json();
            if let Some(list) = all["commands"].as_array_mut() {
                list.retain(|c| {
                    let c = c["command"].as_str().unwrap_or_default();
                    c == p || c.starts_with(&format!("{p} "))
                });
            }
            all
        };
        return Ok(crate::Out {
            json,
            text: Some(help_text(&under)),
        });
    }
    // Global options may come before the command.
    let lead = argv
        .iter()
        .take_while(|w| *w == "--json" || *w == "--dry-run")
        .count();
    let (cmd, n) = find(&argv[lead..])
        .ok_or_else(|| Fail::Usage(format!("unknown command: {}; see --help", argv[lead..].join(" "))))?;
    let mut words = argv[lead + n..].to_vec();
    words.extend_from_slice(&argv[..lead]);
    (cmd.run)(&parse(cmd, &words)?)
}

/// Run a command line: the exit code, stdout and stderr.
pub fn run(argv: &[String]) -> (u8, String, String) {
    let json = argv.iter().take_while(|w| *w != "--").any(|w| w == "--json");
    match dispatch(argv) {
        Ok(out) => {
            let text = match out.text {
                _ if json => out.json.to_string(),
                Some(t) => t,
                None => serde_json::to_string_pretty(&out.json).unwrap_or_default(),
            };
            let code = u8::from(out.json.get("ok") == Some(&Value::Bool(false)));
            (code, format!("{}\n", text.trim_end()), String::new())
        }
        Err(fail) => {
            let (code, why) = match fail {
                Fail::Usage(w) => (2, w),
                Fail::Error(w) => (1, w),
            };
            if json {
                let v = json!({"ok": false, "error": why});
                (code, format!("{v}\n"), String::new())
            } else {
                (code, String::new(), format!("ec-settingsctl: {why}\n"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        // Enough shell for the examples: single quotes group.
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '\'' => quoted = !quoted,
                ' ' if !quoted => out.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
        }
        out.push(cur);
        out
    }

    /// `ec-ctl` forwards these and documents them; its page must match.
    #[test]
    fn ec_ctl_documents_every_command_as_parsed_here() {
        let doc = include_str!("../../../../../../docs/EC-CTL.md");
        for c in COMMANDS {
            let usage = format!("ec-ctl {} {}", c.path, c.args);
            assert!(
                doc.lines().any(|l| l == usage.trim_end()),
                "docs/EC-CTL.md lacks `{usage}`: update ec-ctl/src/table.rs"
            );
        }
    }

    #[test]
    fn every_example_names_its_own_command_and_parses() {
        for c in COMMANDS {
            let w = words(c.example);
            let (found, n) = find(&w).unwrap_or_else(|| panic!("{}", c.example));
            assert_eq!(found.path, c.path);
            parse(found, &w[n..]).unwrap_or_else(|e| panic!("{}: {e:?}", c.example));
        }
    }

    #[test]
    fn the_usage_line_and_the_parsed_options_agree() {
        for c in COMMANDS.iter().filter(|c| !c.raw) {
            for f in c.flags {
                assert!(c.args.contains(f.name), "{} does not document {}", c.path, f.name);
            }
            for w in c.args.split([' ', '[', ']', '|']).filter(|w| w.starts_with("--")) {
                assert!(
                    c.flags.iter().any(|f| f.name == w),
                    "{} does not parse {w}",
                    c.path
                );
            }
        }
    }

    #[test]
    fn help_never_runs_a_command() {
        for c in COMMANDS {
            for h in ["--help", "-h"] {
                let mut argv = words(c.path);
                argv.push(h.to_owned());
                let (code, out, _) = run(&argv);
                assert_eq!(code, 0);
                assert!(out.contains(c.about), "{}", c.path);
            }
        }
        for group in ["bluetooth", "terminal bind", "network wifi"] {
            let mut argv = words(group);
            argv.push("-h".into());
            assert_eq!(run(&argv).0, 0);
        }
        let (code, out, _) = run(&words("help --json"));
        assert_eq!(code, 0);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["commands"].as_array().unwrap().len(), COMMANDS.len());
    }

    #[test]
    fn usage_errors_exit_two_and_print_the_json_shape() {
        let (code, out, _) = run(&words("bluetooth frobnicate --json"));
        assert_eq!(code, 2);
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(run(&words("boot set --bogus")).0, 2);
        assert_eq!(run(&words("updates apply")).0, 2);
        assert_eq!(run(&words("bluetooth pair nonsense")).0, 2);
    }
}
